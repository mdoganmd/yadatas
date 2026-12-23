//! Silmeli kayıt: Sil → kaydet → yeniden aç; doğrulama, belge bilgisi temizliği, geçmiş ve taslakların taşınması (Task 6).
//! Dış denetimler (`leaks`, `kept_outside`) doğrulayıcının kodunu kullanmaz: testin kendi basit aramasıdır.
use crate::drafts::{DraftOp, Fill};
use crate::produce::{final_options, Hooks};
use crate::redact_tests::{assert_kept, contains_anywhere, flat};
use crate::redact_verify::file_leaks;
use crate::workspace::{SaveTarget, Workspace};
use crate::{CoreError, PageRef, RectPt, BACKUP_LIMIT_BYTES};
use mupdf::pdf::PdfDocument;
use mupdf::TextPageFlags;
use std::path::{Path, PathBuf};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures").join(name)
}

fn r(x: f32, y: f32, w: f32, h: f32) -> RectPt {
    RectPt { x, y, w, h }
}

/// Test klasörü; düşünce siler.
struct Dir(PathBuf);

impl Dir {
    fn new(tag: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("pdf-2c6-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }
    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
    fn copy(&self, fixture_name: &str, name: &str) -> PathBuf {
        let p = self.path(name);
        std::fs::copy(fixture(fixture_name), &p).unwrap();
        p
    }
    fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let p = self.path(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn open(path: &Path, pw: Option<&str>) -> Workspace {
    Workspace::open(path.to_path_buf(), pw.map(str::to_owned)).unwrap()
}

fn edit_box(ws: &mut Workspace, rect: RectPt, text: &str, bake: bool) {
    use crate::marks::{FontName, Mark, MarkId, Origin, PlacedMark, Rgb};
    let mark = Mark::TextBox { rect, text: text.into(), font: FontName::Arial, original: None, bake, size: 10., bold: false, italic: false, color: Rgb(0, 0, 0), upright: 0 };
    let page = ws.page_ref(0).unwrap();
    let mut marks = ws.marks(0).unwrap().marks;
    marks.push(PlacedMark { id: MarkId(1000 + marks.len() as u64), origin: Origin::New, mark, font_replaced: None, correction_font: None, view_rotation: 0, behind: false });
    let mut snapshot = (*ws.mark_snapshot).clone();
    snapshot.insert((page.source, page.page), std::sync::Arc::new(marks));
    ws.set_snapshot(std::sync::Arc::new(snapshot));
}

fn correction_source(dir: &Dir) -> Workspace {
    let mut doc = PdfDocument::from_bytes(&xmp_pdf("<title>Ada</title>", false)).unwrap();
    let info = doc.new_object_from_str("<< /Title (Ada) >>").unwrap();
    let info = doc.add_object(&info).unwrap();
    doc.trailer().unwrap().dict_put("Info", info).unwrap();
    let src = dir.path("in.pdf");
    doc.save(src.to_str().unwrap()).unwrap();
    drop(doc);
    open(&src, None)
}

#[test]
fn edit_new_text_contains_old_saves() {
    let dir = Dir::new("edit-contains-old");
    let src = dir.write("in.pdf", &ctl(b"BT /F1 20 Tf 72 700 Td (Ada) Tj ET", "", None));
    let mut ws = open(&src, None);
    let area = r(70., 118., 120., 42.);
    ws.apply_draft(DraftOp::Add(vec![(0, area, Fill::TextOnly)])).unwrap();
    ws.erase().unwrap();
    assert_eq!(ws.applied[0].removed, ["Ada"]);
    // Düzenleme bitiricisi eklenene kadar yalnız silinmiş sayfayı kullan.
    ws.applied = Default::default();
    edit_box(&mut ws, area, "Ada Yılmaz", true);
    let out = dir.path("out.pdf");
    assert!(!save_as(&mut ws, &out, false).unwrap().redaction_verified);
    let pdf = open_pdf(&out, None);
    let text = pdf.load_page(0).unwrap().to_display_list(false).unwrap().to_text_page(TextPageFlags::empty()).unwrap().to_text().unwrap();
    assert!(text.contains("Ada Yılmaz"));
}

#[test]
fn edit_only_save_keeps_metadata() {
    let dir = Dir::new("edit-metadata");
    let mut ws = correction_source(&dir);
    let src = open_pdf(&dir.path("in.pdf"), None);
    let info = |pdf: &PdfDocument| pdf.trailer().unwrap().get_dict("Info").unwrap().unwrap().resolve().unwrap().unwrap().to_string();
    let xmp = |pdf: &PdfDocument| pdf.catalog().unwrap().get_dict("Metadata").unwrap().unwrap().read_stream().unwrap();
    let before = (info(&src), xmp(&src));
    edit_box(&mut ws, r(60., 160., 120., 20.), "Ada Yılmaz", true);
    let out = dir.path("out.pdf");
    save_as(&mut ws, &out, false).unwrap();
    let pdf = open_pdf(&out, None);
    assert_eq!((info(&pdf), xmp(&pdf)), before);
}

#[test]
fn edit_text_missing_after_save_rejected() {
    let dir = Dir::new("edit-missing");
    let path = dir.copy("edit_shared_xobject.pdf", "in.pdf");
    let before = std::fs::read(&path).unwrap();
    let mut ws = open(&path, None);
    edit_box(&mut ws, r(60., 160., 120., 20.), "Yeni metin", true);
    let hooks = Hooks {
        before_marked_bake: Some(|annot| {
            let mut ap = annot.get_dict("AP").unwrap().unwrap().get_dict("N").unwrap().unwrap();
            ap.write_stream_string("").unwrap();
        }),
        ..Default::default()
    };
    assert_eq!(ws.save(SaveTarget::Overwrite, BACKUP_LIMIT_BYTES, &hooks, false, Default::default()).unwrap_err(), CoreError::MarksVerifyFailed);
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn flatten_with_edit_checks_area_before_other_bake() {
    let dir = Dir::new("edit-flatten-area");
    let path = dir.write("in.pdf", &ctl(b"BT /F1 20 Tf 72 700 Td (A) Tj ET", "", None));
    let mut ws = open(&path, None);
    let area = r(70., 118., 30., 42.);
    ws.apply_draft(DraftOp::Add(vec![(0, area, Fill::TextOnly)])).unwrap();
    ws.erase().unwrap();
    edit_box(&mut ws, area, "B", false);
    edit_box(&mut ws, r(130., 118., 120., 30.), "Yeni metin", true);
    let out = dir.path("out.pdf");
    ws.save_flattened(out.clone(), false).unwrap();
    let pdf = open_pdf(&out, None);
    let text = pdf.load_page(0).unwrap().to_display_list(false).unwrap().to_text_page(TextPageFlags::empty()).unwrap().to_text().unwrap();
    assert!(text.contains('B') && text.contains("Yeni metin"));
}

#[test]
fn misplaced_bake_glyph_in_redacted_area_caught() {
    let dir = Dir::new("edit-misplaced");
    let path = dir.write("in.pdf", &ctl(b"BT /F1 20 Tf 72 700 Td (A) Tj ET", "", None));
    let mut ws = open(&path, None);
    let area = r(70., 118., 30., 42.);
    ws.apply_draft(DraftOp::Add(vec![(0, area, Fill::TextOnly)])).unwrap();
    ws.erase().unwrap();
    edit_box(&mut ws, r(130., 118., 120., 30.), "B", true);
    let hooks = Hooks {
        before_marked_bake: Some(|annot| {
            let shifted = annot.get_dict("Rect").unwrap().unwrap();
            let mut annot = annot.clone();
            let mut shifted = shifted.copy_array().unwrap();
            for i in [0, 2] {
                let x = shifted.get_array(i).unwrap().unwrap().as_float().unwrap();
                shifted.array_put(i, mupdf::pdf::PdfObject::new_real(x - 56.).unwrap()).unwrap();
            }
            annot.dict_put("Rect", shifted).unwrap();
        }),
        ..Default::default()
    };
    let before = std::fs::read(&path).unwrap();
    let flat = dir.path("flat.pdf");
    let req = crate::produce::WriteRequest {
        merge: false,
        options: Default::default(),
        pages: ws.list.clone(), target: flat.clone(), keep_encryption: true,
        outline: crate::produce::OutlinePolicy::Remap, allow_replace: true,
        marks: Some(ws.mark_snapshot.clone()), fields: None, flatten: true,
        redactions: None, clean_metadata: false,
        page_info: None,
    };
    assert_eq!(crate::produce::write(&mut ws, req, &hooks).unwrap_err(), CoreError::RedactVerifyFailed);
    assert!(!flat.exists());
    assert_eq!(ws.save(SaveTarget::Overwrite, BACKUP_LIMIT_BYTES, &hooks, false, Default::default()).unwrap_err(), CoreError::RedactVerifyFailed);
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

/// Aramanın bütün eşleşme kutuları (isteğe bağlı tek sayfa) taslak olur; döner: kutular (sayfa, ekran dikdörtgeni).
fn mark(ws: &mut Workspace, needle: &str, only_page: Option<u32>) -> Vec<(u32, RectPt)> {
    let count = ws.info().page_count;
    let hits: Vec<(u32, RectPt)> = ws
        .search(needle, 0, count, 1000)
        .unwrap()
        .into_iter()
        .filter(|h| only_page.is_none_or(|p| p == h.page))
        .flat_map(|h| h.rects.into_iter().map(move |r| (h.page, r)))
        .collect();
    assert!(!hits.is_empty(), "no hit for the marked text");
    ws.apply_draft(DraftOp::Add(hits.iter().map(|(p, r)| (*p, *r, Fill::White)).collect())).unwrap();
    hits
}

/// `FindQuery` (satır sonunu da aşar) eşleşmeleri taslak olur.
fn mark_find(ws: &mut Workspace, needle: &str, page: u32) -> Vec<(u32, RectPt)> {
    let found = ws.find(crate::FindQuery::Text(needle.into()), 1000).unwrap();
    let hits: Vec<(u32, RectPt)> = found.hits.into_iter().filter(|h| h.page == page).flat_map(|h| h.rects.into_iter().map(move |r| (h.page, r))).collect();
    assert!(hits.len() > 2, "the split name must be found too");
    ws.apply_draft(DraftOp::Add(hits.iter().map(|(p, r)| (*p, *r, Fill::White)).collect())).unwrap();
    hits
}

fn save_as(ws: &mut Workspace, path: &Path, clean: bool) -> Result<crate::SaveOutcome, CoreError> {
    ws.save(SaveTarget::As(path.to_path_buf()), BACKUP_LIMIT_BYTES, &Hooks::default(), clean, Default::default())
}

fn open_pdf(path: &Path, pw: Option<&str>) -> PdfDocument {
    let mut d = PdfDocument::open(path.to_str().unwrap()).unwrap();
    if d.needs_password().unwrap() {
        assert!(d.authenticate(pw.unwrap()).unwrap());
    }
    d
}

fn forms(needle: &str) -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("utf8", needle.as_bytes().to_vec()),
        ("utf16be", needle.encode_utf16().flat_map(u16::to_be_bytes).collect()),
        ("utf16le", needle.encode_utf16().flat_map(u16::to_le_bytes).collect()),
    ]
}

fn has(hay: &[u8], pat: &[u8]) -> bool {
    !pat.is_empty() && hay.windows(pat.len()).any(|w| w == pat)
}

/// Dört yol (testin kendi araması): arama, metin çıkarma, ham baytlar, açılmış akışlar ve nesne metinleri. `only_page`: yalnız o sayfanın
/// arama ve metni (başka sayfada aynı metin bilerek duruyor).
pub(super) fn leaks(path: &Path, pw: Option<&str>, needle: &str, only_page: Option<i32>) -> Vec<String> {
    let d = open_pdf(path, pw);
    let (mut found, low) = (Vec::new(), needle.to_lowercase());
    for i in 0..d.page_count().unwrap() {
        if only_page.is_some_and(|p| p != i) {
            continue;
        }
        let page = d.load_page(i).unwrap();
        if !page.search(needle, 20).unwrap().is_empty() {
            found.push(format!("search p{i}"));
        }
        if page.to_text_page(TextPageFlags::empty()).unwrap().to_text().unwrap().to_lowercase().contains(&low) {
            found.push(format!("text p{i}"));
        }
    }
    if only_page.is_none() {
        let raw = std::fs::read(path).unwrap();
        for (tag, pat) in forms(needle) {
            if has(&raw, &pat) {
                found.push(format!("raw {tag}"));
            }
            for x in 1..d.xref_len().unwrap() as i32 {
                let Ok(ind) = d.new_indirect(x, 0) else { continue };
                if ind.resolve().ok().flatten().is_some_and(|o| o.to_string().contains(needle)) {
                    found.push(format!("object {x}"));
                }
                if ind.is_stream().unwrap_or(false) && ind.read_stream().is_ok_and(|b| has(&b, &pat)) {
                    found.push(format!("stream {x} {tag}"));
                }
            }
        }
    }
    found
}

fn dev(a: &crate::QuadPt, b: &crate::QuadPt) -> f32 {
    [(a.ul.x, b.ul.x), (a.ul.y, b.ul.y), (a.ur.x, b.ur.x), (a.ur.y, b.ur.y), (a.ll.x, b.ll.x), (a.ll.y, b.ll.y), (a.lr.x, b.lr.x), (a.lr.y, b.lr.y)]
        .iter()
        .map(|(p, q)| (p - q).abs())
        .fold(0., f32::max)
}

/// Silinmeyen her harf, kaydedilen dosyada ±0,01 pt aynı yerde mi (aynı ekran uzayı); döner: karşılaştırılan harf sayısı.
fn kept_outside(original: &Path, pw: Option<&str>, saved: &Path, page: u32, areas: &[RectPt]) -> usize {
    let (before, after) = (open(original, pw), open(saved, pw));
    let flat = |ws: &Workspace| -> Vec<crate::text::TextChar> { ws.page_text(page).unwrap().into_iter().flat_map(|l| l.chars).collect() };
    let (b, a) = (flat(&before), flat(&after));
    let inside = |q: &crate::QuadPt| {
        let (cx, cy) = ((q.ul.x + q.ur.x + q.ll.x + q.lr.x) / 4., (q.ul.y + q.ur.y + q.ll.y + q.lr.y) / 4.);
        areas.iter().any(|r| cx >= r.x - 0.3 && cx <= r.x + r.w + 0.3 && cy >= r.y - 0.3 && cy <= r.y + r.h + 0.3)
    };
    let mut compared = 0;
    for c in b.iter().filter(|c| !c.c.is_whitespace() && !inside(&c.quad)) {
        assert!(a.iter().any(|x| x.c == c.c && dev(&x.quad, &c.quad) <= 0.01), "letter {:?} moved or lost", c.c);
        compared += 1;
    }
    compared
}

/// Sil → kaydet (Farklı kaydet) → yeniden aç; silinen metinler yok, silinmeyen harfler yerinde, `redaction_verified`.
fn erase_save_verify(name: &str, pw: Option<&str>, marks: &[(&str, Option<u32>)], extra: &[RectPt], clean: bool, absent: &[(&str, Option<i32>)], kept: Option<(u32, usize)>) {
    let dir = Dir::new(&format!("esv-{name}"));
    let original = dir.copy(name, "in.pdf");
    let mut ws = open(&original, pw);
    let mut areas = Vec::new();
    for (needle, page) in marks {
        areas.extend(mark(&mut ws, needle, *page).into_iter().map(|(_, r)| r));
    }
    if !extra.is_empty() {
        ws.apply_draft(DraftOp::Add(extra.iter().map(|r| (0, *r, Fill::White)).collect())).unwrap();
        areas.extend(extra.iter().copied());
    }
    ws.erase().unwrap();
    let out = dir.path("out.pdf");
    let outcome = save_as(&mut ws, &out, clean).unwrap_or_else(|e| panic!("{name}: {e:?}"));
    assert!(outcome.redaction_verified);
    for (needle, page) in absent {
        assert_eq!(leaks(&out, pw, needle, *page), Vec::<String>::new(), "{name}: {needle}");
    }
    if let Some((page, min)) = kept {
        assert!(kept_outside(&original, pw, &out, page, &areas) >= min, "{name}: too few glyphs compared");
    }
}

#[test]
fn erase_save_verify_personal() {
    erase_save_verify("redact_personal.pdf", None, &[("28491057310", Some(0)), ("284 910 573 10", Some(0))], &[], false, &[("28491057310", None), ("284 910 573 10", None)], Some((0, 20)));
}

#[test]
fn erase_save_verify_multiline() {
    // "Mehmet" / "Demir," iki satıra bölünmüş örnek dahil (Ara kalıbıyla bulunur); 2. sayfadaki ad işaretlenmedi.
    let dir = Dir::new("multiline");
    let original = dir.copy("redact_personal.pdf", "in.pdf");
    let mut ws = open(&original, None);
    let areas: Vec<RectPt> = mark_find(&mut ws, "Mehmet Demir", 0).into_iter().map(|(_, r)| r).collect();
    ws.erase().unwrap();
    let out = dir.path("out.pdf");
    assert!(save_as(&mut ws, &out, true).unwrap().redaction_verified);
    for gone in ["olarak ben Mehmet", "Demir, yukaridaki", "Ad Soyad: Mehmet Demir", "Dilekce - Mehmet Demir"] {
        assert_eq!(leaks(&out, None, gone, Some(0)), Vec::<String>::new(), "{gone}");
    }
    assert!(!leaks(&out, None, "Basvuru sahibi olarak ben", Some(0)).is_empty());
    assert!(kept_outside(&original, None, &out, 0, &areas) > 20);
}

#[test]
fn erase_save_verify_rotated() {
    erase_save_verify("redact_rotated.pdf", None, &[("28491057310", Some(0))], &[], false, &[("28491057310", Some(0))], Some((0, 20)));
}

#[test]
fn erase_save_verify_image_text() {
    // Görseldeki yazı piksel: alan çizilir; yanındaki gerçek metin yerinde; alanın pikselleri beyaz (bağımsız görüntü denetimi).
    let area = r(72., 100., 220., 40.);
    erase_save_verify("redact_image_text.pdf", None, &[], &[area], false, &[], Some((0, 10)));
    let dir = Dir::new("esv-image-text-pixels");
    let out = dir.path("out.pdf");
    let mut ws = open(&fixture("redact_image_text.pdf"), None);
    let before = pixel_range(&render_page(&ws), area);
    assert!(before.0 < 128, "the fixture image must carry dark text pixels");
    ws.apply_draft(DraftOp::Add(vec![(0, area, Fill::White)])).unwrap();
    ws.erase().unwrap();
    assert!(save_as(&mut ws, &out, false).unwrap().redaction_verified);
    let saved = open(&out, None);
    assert_eq!(pixel_range(&render_page(&saved), area), (255, 255));
    assert!(!leaks(&out, None, "Gercek metin satiri", Some(0)).is_empty());
}

type Shot = (usize, usize, usize, Vec<u8>);

fn render_page(ws: &Workspace) -> Shot {
    let page = ws.page_ref(0).unwrap();
    let (list, ctm, _) = ws.display_list(page, 1.0, false).unwrap();
    let pix = list.to_pixmap(&ctm, &mupdf::Colorspace::device_rgb(), false).unwrap();
    (pix.width() as usize, pix.height() as usize, pix.n() as usize, pix.samples().to_vec())
}

/// Dikdörtgenin (1 px içeri çekilmiş) içindeki en küçük ve en büyük kanal değeri.
fn pixel_range(shot: &Shot, rect: RectPt) -> (u8, u8) {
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

#[test]
fn erase_save_verify_scan_ocr() {
    erase_save_verify("redact_scan_ocr.pdf", None, &[("28491057310", Some(0))], &[], false, &[("28491057310", None)], Some((0, 5)));
}

#[test]
fn erase_save_verify_incremental() {
    erase_save_verify("redact_incremental.pdf", None, &[("YENI-SURUM", Some(0))], &[], false, &[("YENI-SURUM", None), ("ESKI-SURUM-GIZLI", None)], None);
}

#[test]
fn old_revision_text_gone_after_save() {
    let raw = std::fs::read(fixture("redact_incremental.pdf")).unwrap();
    assert!(has(&raw, b"ESKI-SURUM-GIZLI"), "the fixture must carry the old revision");
    erase_save_verify("redact_incremental.pdf", None, &[("YENI-SURUM", Some(0))], &[], false, &[("ESKI-SURUM-GIZLI", None)], None);
}

#[test]
fn erase_save_verify_annot_field() {
    // Serbest metin, not, form alanı ve alanın iki kutulu eşi; ilgisiz FreeText yerinde.
    erase_save_verify(
        "redact_annot_field.pdf",
        None,
        &[],
        &[r(70., 86., 250., 22.)],
        false,
        &[("Mehmet Demir", None), ("Not: Mehmet Demir", None), ("0532 418 72 90", None)],
        None,
    );
    let dir = Dir::new("esv-annot-keeps");
    let out = dir.path("out.pdf");
    let mut ws = open(&fixture("redact_annot_field.pdf"), None);
    ws.apply_draft(DraftOp::Add(vec![(0, r(70., 86., 250., 22.), Fill::White)])).unwrap();
    ws.erase().unwrap();
    save_as(&mut ws, &out, false).unwrap();
    assert!(!leaks(&out, None, "Bagimsiz not", None).is_empty());
}

#[test]
fn erase_save_verify_xobject() {
    // Ortak Form XObject: 1. sayfadaki çizim silinir, 2. sayfa aynı kalır (aynı metin bilerek duruyor).
    erase_save_verify("redact_xobject.pdf", None, &[("Ortak", Some(0))], &[], false, &[("Ortak", Some(0))], Some((0, 8)));
}

#[test]
fn erase_save_verify_hex() {
    // Onaltılık ve sekizlik dizgeler, Flate akışı ve UTF-16BE not; silme alanı notu da kapsar.
    erase_save_verify("redact_hex.pdf", None, &[("Mehmet", Some(0))], &[r(395., 120., 30., 25.)], false, &[("Mehmet", None), ("Mehmet Demir", None)], Some((0, 3)));
}

#[test]
fn erase_save_verify_encrypted() {
    erase_save_verify("redact_encrypted.pdf", Some("test123"), &[("28491057310", Some(0))], &[], false, &[("28491057310", None)], Some((0, 20)));
}

#[test]
fn erase_save_verify_signed() {
    erase_save_verify("redact_signed.pdf", None, &[("Mehmet Demir", Some(0))], &[], false, &[("Mehmet Demir", None)], Some((0, 5)));
}

#[test]
fn signed_redaction_save_succeeds() {
    let dir = Dir::new("signed");
    let out = dir.path("out.pdf");
    let mut ws = open(&fixture("redact_signed.pdf"), None);
    assert!(ws.signed);
    mark(&mut ws, "Mehmet Demir", Some(0));
    ws.erase().unwrap();
    assert!(save_as(&mut ws, &out, false).unwrap().redaction_verified);
    // Dosya açılır; imza alanı (bayrak) Task 1 notundaki gibi yerinde.
    assert!(open(&out, None).signed);
}

#[test]
fn encrypted_redaction_keeps_password_and_permissions() {
    let dir = Dir::new("enc");
    let out = dir.path("out.pdf");
    let mut ws = open(&fixture("redact_encrypted.pdf"), Some("test123"));
    mark(&mut ws, "28491057310", Some(0));
    ws.erase().unwrap();
    assert!(save_as(&mut ws, &out, false).unwrap().redaction_verified);
    let mut d = PdfDocument::open(out.to_str().unwrap()).unwrap();
    assert!(d.needs_password().unwrap());
    assert!(!d.authenticate("yanlis").unwrap());
    assert!(d.authenticate("test123").unwrap());
    let original = {
        let mut o = PdfDocument::open(fixture("redact_encrypted.pdf").to_str().unwrap()).unwrap();
        assert!(o.authenticate("test123").unwrap());
        o.permissions().bits()
    };
    assert_eq!(d.permissions().bits(), original);
}

#[test]
fn leak_check_finds_every_encoding() {
    let bytes = std::fs::read(fixture("redact_hex.pdf")).unwrap();
    // Düz UTF-8 "Mehmet" ham baytlarda yok (hex, sekizlik, Flate, UTF-16BE): kodlamalı arama şart.
    assert!(!has(&bytes, b"Mehmet"));
    assert!(file_leaks(&bytes, None, &["Mehmet"], true).unwrap());
    assert!(file_leaks(&bytes, None, &["Mehmet Demir"], true).unwrap());
    assert!(!file_leaks(&bytes, None, &["Ahmet Yilmaz"], true).unwrap());
}

#[test]
fn verify_catches_leak_via_hook() {
    let dir = Dir::new("hook");
    let target = dir.copy("redact_personal.pdf", "doc.pdf");
    let mut ws = open(&target, None);
    mark(&mut ws, "28491057310", Some(0));
    ws.erase().unwrap();
    // Bekleyen bir taslak da var: durumun parçası.
    ws.apply_draft(DraftOp::Add(vec![(1, r(10., 20., 50., 30.), Fill::White)])).unwrap();
    ws.undo().unwrap();
    ws.redo().unwrap();
    let before = std::fs::read(&target).unwrap();
    let snapshot = |ws: &Workspace| (ws.list.clone(), ws.applied.to_vec(), (*ws.drafts).clone(), ws.history.can_undo(), ws.history.can_redo(), ws.sources.len(), ws.primary, ws.info().redacted, ws.info().drafts);
    let state = snapshot(&ws);
    assert!(state.3 && state.8 == 1 && !state.1.is_empty());
    let hooks = Hooks { leak_redacted: true, ..Default::default() };
    for target_kind in [SaveTarget::Overwrite, SaveTarget::As(dir.path("other.pdf"))] {
        let is_as = matches!(target_kind, SaveTarget::As(_));
        assert_eq!(ws.save(target_kind, BACKUP_LIMIT_BYTES, &hooks, false, Default::default()).unwrap_err(), CoreError::RedactVerifyFailed);
        assert_eq!(std::fs::read(&target).unwrap(), before);
        if is_as {
            assert!(!dir.path("other.pdf").exists());
        }
        assert!(snapshot(&ws) == state, "the workspace must be unchanged after a rejected save");
    }
    let leftovers: Vec<_> = std::fs::read_dir(&dir.0).unwrap().filter_map(Result::ok).filter(|e| e.file_name().to_string_lossy().ends_with(".tmp")).collect();
    assert!(leftovers.is_empty());
}

#[test]
fn kept_glyphs_checked_on_save_after_page_rotation() {
    // Sil → sayfayı döndür → kaydet geçer; harfler ekranda (döndürülmüş) aynı yerde (bağımsız karşılaştırma).
    let dir = Dir::new("rot");
    let out = dir.path("out.pdf");
    let mut ws = open(&fixture("redact_personal.pdf"), None);
    mark(&mut ws, "28491057310", Some(0));
    ws.erase().unwrap();
    let mut pages = ws.list.clone();
    pages[0] = PageRef { rotation: 90, ..pages[0] };
    ws.apply(pages).unwrap();
    let before: Vec<_> = ws.page_text(0).unwrap().into_iter().flat_map(|l| l.chars).collect();
    assert!(save_as(&mut ws, &out, false).unwrap().redaction_verified);
    let after: Vec<_> = open(&out, None).page_text(0).unwrap().into_iter().flat_map(|l| l.chars).collect();
    assert!(before.len() > 200);
    for c in before.iter().filter(|c| !c.c.is_whitespace()) {
        assert!(after.iter().any(|a| a.c == c.c && dev(&a.quad, &c.quad) <= 0.01), "letter {:?} moved", c.c);
    }
    assert!(leaks(&out, None, "28491057310", None).is_empty());
}

#[test]
fn shifted_content_fails_glyph_check_with_and_without_rotation() {
    // Kayıtta sayfa kutusu 5 pt kayarsa (harfler yer değiştirir) silme doğrulaması reddeder; döndürülmüş sayfada da.
    for rotation in [0u16, 90] {
        let dir = Dir::new(&format!("shift-{rotation}"));
        let target = dir.copy("redact_personal.pdf", "doc.pdf");
        let mut ws = open(&target, None);
        mark(&mut ws, "28491057310", Some(0));
        ws.erase().unwrap();
        let mut pages = ws.list.clone();
        pages[0] = PageRef { rotation, ..pages[0] };
        ws.apply(pages).unwrap();
        let before = std::fs::read(&target).unwrap();
        let hooks = Hooks { shift_crop: true, ..Default::default() };
        assert_eq!(ws.save(SaveTarget::Overwrite, BACKUP_LIMIT_BYTES, &hooks, false, Default::default()).unwrap_err(), CoreError::RedactVerifyFailed, "rotation {rotation}");
        assert_eq!(std::fs::read(&target).unwrap(), before);
        // Kanca olmadan aynı kayıt geçer.
        assert!(ws.save(SaveTarget::Overwrite, BACKUP_LIMIT_BYTES, &Hooks::default(), false, Default::default()).unwrap().redaction_verified);
    }
}

#[test]
fn same_text_unmarked_elsewhere_does_not_fail() {
    let dir = Dir::new("same");
    let out = dir.path("out.pdf");
    let mut ws = open(&fixture("redact_personal.pdf"), None);
    mark(&mut ws, "Mehmet Demir", Some(0));
    ws.erase().unwrap();
    // Belge bilgisi ve XMP'deki ad da kalkar (kutucuk); 2. sayfadaki ad işaretlenmedi.
    assert!(save_as(&mut ws, &out, true).unwrap().redaction_verified);
    assert!(leaks(&out, None, "Mehmet Demir", Some(0)).is_empty());
    assert!(!leaks(&out, None, "Mehmet Demir", Some(1)).is_empty());
}

#[test]
fn text_outside_pages_fails_save() {
    let dir = Dir::new("outside");
    // Ad belge bilgisinde (`/Info` başlığı ve yazarı) ve XMP'de kalıyor.
    let target = dir.copy("redact_personal.pdf", "doc.pdf");
    let mut ws = open(&target, None);
    mark(&mut ws, "Mehmet Demir", Some(0));
    ws.erase().unwrap();
    let before = std::fs::read(&target).unwrap();
    assert_eq!(ws.save(SaveTarget::Overwrite, BACKUP_LIMIT_BYTES, &Hooks::default(), false, Default::default()).unwrap_err(), CoreError::RedactVerifyFailed);
    assert_eq!(std::fs::read(&target).unwrap(), before);
    assert!(ws.info().redacted > 0);
    // Temizlik açıkken geçer.
    assert!(ws.save(SaveTarget::Overwrite, BACKUP_LIMIT_BYTES, &Hooks::default(), true, Default::default()).unwrap().redaction_verified);

    // Ad bir yer imi başlığında: temizlik yetmez.
    let outline = dir.path("outline.pdf");
    let mut doc = PdfDocument::open(fixture("redact_personal.pdf").to_str().unwrap()).unwrap();
    doc.set_outlines(&[mupdf::Outline { title: "Mehmet Demir dilekcesi".into(), uri: Some("https://example.com/x".into()), dest: None, down: vec![] }]).unwrap();
    doc.save(outline.to_str().unwrap()).unwrap();
    let mut ws = open(&outline, None);
    mark(&mut ws, "Mehmet Demir", Some(0));
    ws.erase().unwrap();
    let before = std::fs::read(&outline).unwrap();
    for clean in [false, true] {
        assert_eq!(ws.save(SaveTarget::Overwrite, BACKUP_LIMIT_BYTES, &Hooks::default(), clean, Default::default()).unwrap_err(), CoreError::RedactVerifyFailed);
        assert_eq!(std::fs::read(&outline).unwrap(), before);
    }
}

/// İki sayfa; ikisinde de "Gizli Kisi 5551". `variant`: belge bilgisi (doğrudan / dolaylı değer), `/Type`'sız ek dosya tanımı ya da hiçbiri.
fn info_pdf(variant: &str) -> Vec<u8> {
    let (mut catalog, mut trailer, mut extra) = ("<< /Type /Catalog /Pages 2 0 R".to_string(), String::new(), Vec::new());
    match variant {
        "info_direct" => trailer = "/Info << /Subject (Gizli Kisi 5551 notu) >>".into(),
        "info_indirect" => {
            trailer = "/Info 8 0 R".into();
            extra = vec![d("<< /Subject 9 0 R >>"), d("(Gizli Kisi 5551 notu)")];
        }
        "ef_name" => {
            catalog += " /Names << /EmbeddedFiles << /Names [(Gizli Kisi 5551) 8 0 R] >> >>";
            extra = vec![d("<< /Type /Filespec /F (x.txt) >>")];
        }
        "ef_kids" => {
            catalog += " /Names << /EmbeddedFiles << /Kids [9 0 R] >> >>";
            extra = vec![d("<< /Type /Filespec /F (x.txt) >>"), d("<< /Names [(Gizli Kisi 5551) 8 0 R] /Limits [(a) (z)] >>")];
        }
        "direct_filespec" => catalog += " /AF [<< /UF (a.txt) /Desc (Gizli Kisi 5551 notu) >>]",
        "filespec" => {
            catalog += " /AF [8 0 R]";
            extra = vec![d("<< /UF (a.txt) /Desc 9 0 R >>"), d("(Gizli Kisi 5551 notu)")];
        }
        _ => {}
    }
    catalog += " >>";
    let mut objs = vec![
        d(&catalog),
        d("<< /Type /Pages /Kids [3 0 R 6 0 R] /Count 2 >>"),
        d(&format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] {FONT_RES} /Contents 4 0 R >>")),
        s("", &text(b"(Gizli Kisi 5551)")),
        d(HELV),
        d(&format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] {FONT_RES} /Contents 7 0 R >>")),
        s("", &text(b"(Gizli Kisi 5551)")),
    ];
    objs.extend(extra);
    pdf(&objs, &trailer)
}

fn info_ws(dir: &Dir, variant: &str) -> Workspace {
    let src = dir.write("in.pdf", &info_pdf(variant));
    let mut ws = open(&src, None);
    mark(&mut ws, "Gizli Kisi 5551", Some(0));
    ws.erase().unwrap();
    ws
}

#[test]
fn off_page_values_are_scanned_without_exemption() {
    // Aynı cümle 2. sayfada işaretlenmedi (izinli) ama belge bilgisinde (doğrudan ya da dolaylı değer) ya da `/Type`'sız ek dosya tanımında da var.
    for variant in ["info_direct", "info_indirect", "filespec", "direct_filespec", "ef_name", "ef_kids"] {
        let dir = Dir::new(&format!("offpage-{variant}"));
        let mut ws = info_ws(&dir, variant);
        let out = dir.path("out.pdf");
        assert_eq!(save_as(&mut ws, &out, false).unwrap_err(), CoreError::RedactVerifyFailed, "{variant}");
        assert!(!out.exists());
        if variant.starts_with("info") {
            assert!(save_as(&mut ws, &out, true).unwrap().redaction_verified, "{variant}: cleanup removes Info");
        }
    }
    // Denetim: aynı belgede cümle yalnız sayfalardaysa kayıt geçer (izin sayfa metni için çalışıyor).
    let dir = Dir::new("offpage-none");
    let mut ws = info_ws(&dir, "none");
    assert!(save_as(&mut ws, &dir.path("out.pdf"), false).unwrap().redaction_verified);
}

#[test]
fn xmp_entities_are_decoded_before_scanning() {
    for xmp in ["Gizli &#75;isi 5551 notu", "Gizli &#x4B;isi 5551 notu", "Gizli &#0000000000000075;isi 5551 notu", "Gizli &#x00000000004B;isi 5551 notu", "Gizli Kisi 5551 notu"] {
        let dir = Dir::new("xmp-entity");
        let src = dir.write("in.pdf", &xmp_pdf(xmp, true));
        let mut ws = open(&src, None);
        mark(&mut ws, "Gizli Kisi 5551", Some(0));
        ws.erase().unwrap();
        assert_eq!(save_as(&mut ws, &dir.path("out.pdf"), false).unwrap_err(), CoreError::RedactVerifyFailed, "{xmp}");
    }
}

#[test]
fn nested_metadata_in_direct_annotation_is_cleaned() {
    let dir = Dir::new("nested-meta");
    let bytes = pdf(
        &[
            d("<< /Type /Catalog /Pages 2 0 R >>"),
            d("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
            d(&format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] {FONT_RES} /Contents 4 0 R /Annots [<< /Type /Annot /Subtype /Text /Rect [500 20 520 40] /Contents (x) /Metadata 6 0 R >>] >>")),
            s("", &text(b"(Gizli Kisi 5551)")),
            d(HELV),
            s("/Type /Metadata /Subtype /XML", b"<x:xmpmeta>Kalan aciklama</x:xmpmeta>"),
        ],
        "",
    );
    let src = dir.write("in.pdf", &bytes);
    let mut ws = open(&src, None);
    mark(&mut ws, "Gizli Kisi 5551", Some(0));
    ws.erase().unwrap();
    let out = dir.path("out.pdf");
    assert!(save_as(&mut ws, &out, true).unwrap().redaction_verified);
    assert!(!has_xmp(&open_pdf(&out, None)));
}

#[test]
fn write_derives_redactions_for_erased_pages() {
    // Çağıran `redactions: None` verse de silinmiş sayfa yazan her yol doğrulanır (belge bilgisinde silinen cümle var).
    let dir = Dir::new("write-derive");
    let mut ws = info_ws(&dir, "info_direct");
    let out = dir.path("out.pdf");
    let req = crate::WriteRequest {
        merge: false,
        options: Default::default(),
        pages: ws.list.clone(),
        target: out.clone(),
        keep_encryption: true,
        outline: crate::OutlinePolicy::Remap,
        allow_replace: false,
        marks: None,
        fields: None,
        flatten: false,
        redactions: None,
        clean_metadata: false,
        page_info: None,
    };
    assert_eq!(ws.write(req).unwrap_err(), CoreError::RedactVerifyFailed);
    assert!(!out.exists());
}

#[test]
fn free_slots_are_read_from_the_xref_table() {
    let bytes = pdf(&[d("<< /Type /Catalog /Pages 2 0 R >>"), d("<< /Type /Pages /Kids [] /Count 0 >>")], "");
    let free = crate::redact_verify::free_slots_for_test(&bytes).unwrap();
    assert!(free.contains(&0) && !free.contains(&1) && !free.contains(&2));
}

#[test]
fn dotless_i_text_elsewhere_keeps_left_consistent() {
    // "imak" silinir; başka satırdaki "İMAK" (glif adı Idotaccent) MuPDF aramasıyla eşleşmeyebilir ama Türkçe katlamayla eşleşir:
    // kayıttaki `left` ikisinin büyüğü olmalı, yoksa doğrulama gereksiz reddederdi.
    let dir = Dir::new("dotless");
    let font = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding << /Type /Encoding /BaseEncoding /WinAnsiEncoding /Differences [1 /Idotaccent] >> >>";
    let bytes = pdf(
        &[
            d("<< /Type /Catalog /Pages 2 0 R >>"),
            d("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
            d(&format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] {FONT_RES} /Contents 4 0 R >>")),
            s("", b"BT /F1 14 Tf 72 700 Td (imak) Tj ET\nBT /F1 14 Tf 72 600 Td (\x01MAK) Tj ET\n"),
            d(font),
        ],
        "",
    );
    let src = dir.write("in.pdf", &bytes);
    let mut ws = open(&src, None);
    ws.apply_draft(DraftOp::Add(vec![(0, r(70., 126., 60., 22.), Fill::White)])).unwrap();
    ws.erase().unwrap();
    assert_eq!(ws.applied[0].removed, ["imak"]);
    assert_eq!(ws.applied[0].left, [("imak".to_string(), 1)]);
    assert!(save_as(&mut ws, &dir.path("out.pdf"), false).unwrap().redaction_verified);
}

#[test]
fn rejected_save_as_keeps_history_source_alive() {
    // Önceki yola Farklı kaydet; o dosyayı yalnız geçmiş tutuyor ve yedek bütçesi yok. Doğrulama reddederse kaynak bırakılmaz, geçmiş durur.
    let dir = Dir::new("release");
    let a = dir.copy("report.pdf", "a.pdf");
    let mut ws = open(&a, None);
    let mut pages = ws.list.clone();
    pages[0] = PageRef { rotation: 90, ..pages[0] };
    ws.apply(pages).unwrap();
    save_as(&mut ws, &dir.path("b.pdf"), false).unwrap();
    mark(&mut ws, "Lorem ipsum", Some(0));
    ws.erase().unwrap();
    let before = std::fs::read(&a).unwrap();
    // İşaret: kaynak nesnesi yeniden açılırsa (bırakılıp geri kurulursa) boyutlar dosyadan yeniden okunur ve işaret kaybolur.
    ws.sources[0].sizes[0].width = 1.0;
    let hooks = Hooks { leak_redacted: true, ..Default::default() };
    assert_eq!(ws.save(SaveTarget::As(a.clone()), 0, &hooks, false, Default::default()).unwrap_err(), CoreError::RedactVerifyFailed);
    assert_eq!(ws.sources[0].sizes[0].width, 1.0, "the source must not have been released and reopened");
    assert_eq!(std::fs::read(&a).unwrap(), before);
    assert!(ws.history.can_undo());
    assert!(ws.sources[0].bytes.is_none() && ws.sources[0].doc.page_count() == 100, "the history source must stay open");
}

fn has_xmp(doc: &PdfDocument) -> bool {
    (1..doc.xref_len().unwrap() as i32).any(|x| doc.xref_object(x).ok().flatten().is_some_and(|o| crate::produce::is_xml_metadata(&o).unwrap_or(false)))
}

#[test]
fn clean_metadata_removes_info_and_xmp() {
    let dir = Dir::new("clean");
    let out = dir.path("out.pdf");
    let mut ws = open(&fixture("redact_personal.pdf"), None);
    mark(&mut ws, "28491057310", Some(0));
    ws.erase().unwrap();
    save_as(&mut ws, &out, true).unwrap();
    let d = open_pdf(&out, None);
    assert!(d.trailer().unwrap().get_dict("Info").unwrap().is_none());
    assert!(d.catalog().unwrap().get_dict("Metadata").unwrap().is_none());
    assert!(!has_xmp(&d));
    assert!(leaks(&out, None, "Dilekce Mehmet Demir", None).is_empty());
}

#[test]
fn without_clean_metadata_info_kept() {
    let dir = Dir::new("noclean");
    let out = dir.path("out.pdf");
    let mut ws = open(&fixture("redact_personal.pdf"), None);
    mark(&mut ws, "28491057310", Some(0));
    ws.erase().unwrap();
    save_as(&mut ws, &out, false).unwrap();
    let d = open_pdf(&out, None);
    assert!(d.trailer().unwrap().get_dict("Info").unwrap().is_some());
    assert!(has_xmp(&d));
    assert!(!leaks(&out, None, "Dilekce Mehmet Demir", None).is_empty());
}

#[test]
fn ctrl_s_after_erase_runs_redaction_verify() {
    let dir = Dir::new("ctrl-s");
    let target = dir.copy("redact_personal.pdf", "doc.pdf");
    let mut ws = open(&target, None);
    mark(&mut ws, "28491057310", Some(0));
    ws.erase().unwrap();
    let outcome = ws.save(SaveTarget::Overwrite, BACKUP_LIMIT_BYTES, &Hooks::default(), false, Default::default()).unwrap();
    assert!(outcome.redaction_verified);
    assert!(leaks(&target, None, "28491057310", None).is_empty());
    // Belge bilgisi temizlenmez (kutucuk yalnız Uygula'da).
    assert!(!leaks(&target, None, "Dilekce Mehmet Demir", None).is_empty());
}

#[test]
fn redaction_save_clears_history_and_releases_backups() {
    let dir = Dir::new("history");
    for overwrite in [true, false] {
        let target = dir.copy("redact_personal.pdf", &format!("doc-{overwrite}.pdf"));
        let mut ws = open(&target, None);
        mark(&mut ws, "28491057310", Some(0));
        ws.erase().unwrap();
        assert!(ws.info().can_undo && ws.info().redacted > 0);
        let outcome = if overwrite {
            ws.save(SaveTarget::Overwrite, BACKUP_LIMIT_BYTES, &Hooks::default(), false, Default::default()).unwrap()
        } else {
            save_as(&mut ws, &dir.path("copy.pdf"), false).unwrap()
        };
        assert!(outcome.history_cleared && outcome.redaction_verified);
        assert!(!outcome.info.can_undo && !outcome.info.can_redo);
        assert_eq!((outcome.info.redacted, outcome.info.redacted_objects, outcome.info.drafts), (0, 0, 0));
        assert_eq!(ws.backup_bytes(), 0, "overwrite {overwrite}");
        assert!(ws.applied.is_empty() && ws.undo().is_none());
    }
}

fn report_two_pages(ws: &mut Workspace) {
    let (p0, p1) = (ws.list[0], ws.list[1]);
    ws.apply(vec![p1, p0]).unwrap();
}

#[test]
fn plain_save_keeps_history_and_moves_drafts() {
    let dir = Dir::new("plain");
    let target = dir.copy("report.pdf", "doc.pdf");
    let mut ws = open(&target, None);
    report_two_pages(&mut ws);
    let screen = r(10., 20., 50., 30.);
    ws.apply_draft(DraftOp::Add(vec![(0, screen, Fill::White)])).unwrap();
    let outcome = ws.save(SaveTarget::Overwrite, u64::MAX, &Hooks::default(), false, Default::default()).unwrap();
    assert!(!outcome.redaction_verified && outcome.info.can_undo);
    assert_eq!(outcome.info.drafts, 1);
    let drafts = ws.drafts();
    assert_eq!((drafts.len(), drafts[0].page), (1, 0));
    assert!((drafts[0].rect.x - 10.).abs() < 0.01 && (drafts[0].rect.w - 50.).abs() < 0.01);
    // Yeni taslak kimliğiyle silinebilir ve geri alma eski geçmişe döner.
    ws.apply_draft(DraftOp::Delete(vec![drafts[0].id])).unwrap();
    assert!(ws.drafts().is_empty());
    ws.undo().unwrap();
    ws.undo().unwrap();
    assert!(ws.drafts().is_empty());
    ws.redo().unwrap();
    assert_eq!(ws.drafts().len(), 1);
}

#[test]
fn plain_save_without_backup_room_moves_drafts() {
    let dir = Dir::new("noroom");
    let target = dir.copy("report.pdf", "doc.pdf");
    let mut ws = open(&target, None);
    report_two_pages(&mut ws);
    // Eski anahtar (kaynak 0, sayfa 0) listenin 2. sırasında; yeni dosyada o sayfa 1. sırada. Başka sırada duran bir taslak da var.
    ws.apply_draft(DraftOp::Add(vec![(0, r(10., 20., 50., 30.), Fill::White), (1, r(100., 120., 40., 20.), Fill::Black)])).unwrap();
    let outcome = ws.save(SaveTarget::Overwrite, 0, &Hooks::default(), false, Default::default()).unwrap();
    assert!(outcome.history_cleared && !outcome.info.can_undo);
    let drafts = ws.drafts();
    assert_eq!(drafts.len(), 2);
    let on = |page: u32| drafts.iter().find(|d| d.page == page).unwrap();
    assert!((on(0).rect.x - 10.).abs() < 0.01 && on(0).fill == Fill::White);
    assert!((on(1).rect.x - 100.).abs() < 0.01 && on(1).fill == Fill::Black);
    // Kimlikler tekil: ikisi de ayrı ayrı silinebilir.
    ws.apply_draft(DraftOp::Delete(vec![on(0).id])).unwrap();
    assert_eq!(ws.drafts().len(), 1);
    assert_eq!(ws.info().drafts, 1);
}

#[test]
fn duplicate_page_drafts_get_unique_ids_after_save() {
    let dir = Dir::new("dup");
    let target = dir.copy("report.pdf", "doc.pdf");
    let mut ws = open(&target, None);
    let p0 = ws.list[0];
    ws.apply(vec![p0, p0]).unwrap();
    ws.apply_draft(DraftOp::Add(vec![(0, r(10., 20., 50., 30.), Fill::White)])).unwrap();
    assert_eq!(ws.drafts().len(), 2);
    ws.save(SaveTarget::Overwrite, 0, &Hooks::default(), false, Default::default()).unwrap();
    let drafts = ws.drafts();
    assert_eq!(drafts.len(), 2);
    assert_ne!(drafts[0].id, drafts[1].id);
    assert_eq!(ws.info().drafts, 2);
}

#[test]
fn extract_and_split_from_redacted_copy_verified() {
    let dir = Dir::new("split");
    let mut ws = open(&fixture("redact_personal.pdf"), None);
    mark(&mut ws, "28491057310", Some(0));
    ws.erase().unwrap();
    let pages = vec![ws.list[0]];
    assert!(ws.pending_redactions(&pages).is_some());
    let (file, _) = ws.extract(pages, &dir.0, "parca").unwrap();
    assert!(leaks(&file, None, "28491057310", None).is_empty());
    assert!(!leaks(&file, None, "Telefon", Some(0)).is_empty());
    let rep = ws.split(vec![vec![0], vec![1]], &dir.0, "bolum", None);
    assert!(rep.failed.is_none() && rep.written.len() == 2);
    for f in &rep.written {
        assert!(leaks(f, None, "28491057310", None).is_empty());
    }
    assert!(ws.source_redactions(&[ws.list[1]]).is_some());
    assert!(ws.info().can_undo && ws.info().redacted > 0);
}

#[test]
fn extract_and_split_reject_a_leaking_copy() {
    // Silinen cümle bir ek dosya tanımında duruyor (belge bilgisi temizliği onu silmez): Ayır ve Böl aynı doğrulamadan geçtiği için reddedilir.
    let dir = Dir::new("split-reject");
    let mut ws = info_ws(&dir, "direct_filespec");
    let first = ws.list[0];
    assert_eq!(ws.extract(vec![first], &dir.0, "parca").unwrap_err(), CoreError::RedactVerifyFailed);
    let rep = ws.split(vec![vec![0]], &dir.0, "bolum", None);
    assert_eq!(rep.failed.map(|f| f.1), Some(CoreError::RedactVerifyFailed));
    assert!(rep.written.is_empty());
}

#[test]
fn mixed_list_saves_from_the_redacted_copy() {
    let dir = Dir::new("mixed");
    let mut ws = open(&fixture("redact_personal.pdf"), None);
    mark(&mut ws, "28491057310", Some(0));
    ws.erase().unwrap();
    let extra = ws.add_source(fixture("small.pdf"), None).unwrap();
    let mut pages = ws.list.clone();
    pages.push(PageRef { source: extra.source, page: 0, rotation: 0 });
    ws.apply(pages).unwrap();
    // Taban silinmemiş özgün dosya (kaynak 0) değil, silinmiş kopya (kaynak 1) olur.
    assert_eq!(ws.base_source(&ws.list), 1);
    let out = dir.path("out.pdf");
    assert!(save_as(&mut ws, &out, false).unwrap().redaction_verified);
    assert!(leaks(&out, None, "28491057310", None).is_empty());
    assert_eq!(open(&out, None).info().page_count, 3);
}

#[test]
fn redaction_save_options_locked() {
    for keep in [true, false] {
        let o = final_options(keep, true);
        assert!(o.decompress() && o.compress() && o.garbage());
        assert!(o.compress_images() && !o.compress_fonts() && !o.incremental());
        assert!(o.garbage_level() == 4, "garbage 4");
    }
    let plain = final_options(true, false);
    assert!(!plain.decompress() && plain.compress() && !plain.compress_images() && !plain.incremental());
}

// ---------------------------------------------------------------- elle yazılan PDF'ler

enum Obj {
    D(String),
    S(String, Vec<u8>),
}

fn d(s: &str) -> Obj {
    Obj::D(s.to_string())
}

fn s(dict: &str, data: &[u8]) -> Obj {
    Obj::S(dict.to_string(), data.to_vec())
}

/// 1'den başlayan ardışık nesneler; nesne 1 katalog. `trailer`: trailer sözlüğüne eklenecek girdiler.
fn pdf(objs: &[Obj], trailer: &str) -> Vec<u8> {
    let mut o = b"%PDF-1.7\n".to_vec();
    let mut offs = Vec::new();
    for (n, body) in objs.iter().enumerate() {
        offs.push(o.len());
        match body {
            Obj::D(t) => o.extend(format!("{} 0 obj\n{t}\nendobj\n", n + 1).as_bytes()),
            Obj::S(dict, data) => {
                o.extend(format!("{} 0 obj\n<< {dict} /Length {} >>\nstream\n", n + 1, data.len()).as_bytes());
                o.extend(data);
                o.extend(b"\nendstream\nendobj\n");
            }
        }
    }
    let x = o.len();
    o.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for f in offs {
        o.extend(format!("{f:010} 00000 n \n").as_bytes());
    }
    o.extend(format!("trailer\n<< /Size {} /Root 1 0 R {trailer} >>\nstartxref\n{x}\n%%EOF\n", objs.len() + 1).as_bytes());
    o
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for x in data {
        a = (a + u32::from(*x)) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

/// Geçerli zlib akışı (depolanmış blok): yeni paket gerekmez.
/// Geçerli zlib akışı (sabit Huffman, yalnız harfler): sıkıştırılmış baytlarda düz metin görünmez; yeni paket gerekmez.
fn zlib_fixed(data: &[u8]) -> Vec<u8> {
    let (mut out, mut acc, mut n) = (vec![0x78u8, 0x01], 0u32, 0u32);
    let mut bits = |out: &mut Vec<u8>, v: u32, len: u32, msb_first: bool| {
        for i in 0..len {
            let bit = if msb_first { (v >> (len - 1 - i)) & 1 } else { (v >> i) & 1 };
            acc |= bit << n;
            n += 1;
            if n == 8 {
                out.push(acc as u8);
                (acc, n) = (0, 0);
            }
        }
    };
    bits(&mut out, 1, 1, false); // BFINAL
    bits(&mut out, 1, 2, false); // BTYPE = 01 (sabit Huffman)
    for &b in data {
        if b < 144 {
            bits(&mut out, 0x30 + u32::from(b), 8, true);
        } else {
            bits(&mut out, 0x190 + u32::from(b) - 144, 9, true);
        }
    }
    bits(&mut out, 0, 7, true); // blok sonu
    if n > 0 {
        out.push(acc as u8);
    }
    out.extend(adler32(data).to_be_bytes());
    out
}

/// Geçerli önek, sonra geçersiz blok (BTYPE=11) ve bağımsız `tail` baytları: MuPDF yalnız önekini çözer.
fn zlib_corrupt(prefix: &[u8], tail: &[u8]) -> Vec<u8> {
    let n = prefix.len() as u16;
    let mut v = vec![0x78, 0x01, 0x00];
    v.extend(n.to_le_bytes());
    v.extend((!n).to_le_bytes());
    v.extend(prefix);
    v.push(0x07);
    v.extend(tail);
    v
}

const FONT_RES: &str = "/Resources << /Font << /F1 5 0 R >> >>";
const HELV: &str = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>";

fn text(s: &[u8]) -> Vec<u8> {
    [b"BT /F1 14 Tf 72 700 Td ".as_slice(), s, b" Tj ET\n"].concat()
}

/// Tek sayfa: içerik akışı ve isteğe bağlı tek Text açıklaması.
fn ctl(content: &[u8], content_filter: &str, annot_contents: Option<&str>) -> Vec<u8> {
    let mut objs = vec![
        d("<< /Type /Catalog /Pages 2 0 R >>"),
        d("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
        d(&format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] {FONT_RES} /Contents 4 0 R{} >>", if annot_contents.is_some() { " /Annots [6 0 R]" } else { "" })),
        s(content_filter, content),
        d(HELV),
    ];
    if let Some(c) = annot_contents {
        objs.push(d(&format!("<< /Type /Annot /Subtype /Text /Rect [400 700 420 720] /Contents {c} /F 4 >>")));
    }
    pdf(&objs, "")
}

fn hex_of(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}

fn utf16be(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_be_bytes).collect()
}

/// Her kodlama ve bölünmüş metin durumu için ayrı olumlu denetim dosyası: (ad, dosya, aranan, bulunmalı mı).
fn controls() -> Vec<(&'static str, Vec<u8>, &'static str, bool)> {
    const N: &str = "Mehmet Demir";
    let t = |s: &[u8]| text(s);
    let xmp = pdf(
        &[
            d("<< /Type /Catalog /Pages 2 0 R /Metadata 6 0 R >>"),
            d("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
            d(&format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] {FONT_RES} /Contents 4 0 R >>")),
            s("", &t(b"(Kalan satir)")),
            d(HELV),
            s("/Type /Metadata /Subtype /XML", "<x:xmpmeta><dc:creator>Şükrü Işık</dc:creator></x:xmpmeta>".as_bytes()),
        ],
        "",
    );
    let imgdict = pdf(
        &[
            d("<< /Type /Catalog /Pages 2 0 R >>"),
            d("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
            d("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 5 0 R >> /XObject << /Im0 6 0 R >> >> /Contents 4 0 R >>"),
            s("", b"q 50 0 0 50 72 600 cm /Im0 Do Q\nBT /F1 14 Tf 72 700 Td (Kalan satir) Tj ET\n"),
            d(HELV),
            s("/Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 /Alt (Mehmet Demir)", &[0x80]),
        ],
        "",
    );
    vec![
        ("plain", ctl(&t(b"(Mehmet Demir)"), "", None), N, true),
        ("hex", ctl(&t(format!("<{}>", hex_of(N.as_bytes())).as_bytes()), "", None), N, true),
        ("octal", ctl(&t(b"(\\115ehmet \\104emir)"), "", None), N, true),
        ("flate", ctl(&zlib_fixed(&t(b"(Mehmet Demir)")), "/Filter /FlateDecode", None), N, true),
        ("utf16_bom", ctl(&t(b"(x)"), "", Some(&format!("<FEFF{}>", hex_of(&utf16be(N))))), N, true),
        ("utf16_nobom", ctl(&t(format!("<{}>", hex_of(&utf16be(N))).as_bytes()), "", None), N, true),
        ("pdfdoc", ctl(&t(b"(x)"), "", Some("(M\\374d\\374r \\307elik)")), "Müdür Çelik", true),
        ("utf8", xmp, "Şükrü Işık", true),
        // Ayrı Tj'lerle bölünmüş, ardından TJ içinde sözcük arası kaydırma: eski iki birleşimin (bitişik / her işlemde boşluklu) hiçbiri bulamazdı.
        ("split_gap", ctl(b"BT /F1 14 Tf 72 700 Td (Meh) Tj [(met) -300 (Demir)] TJ ET\n", "", None), N, true),
        ("split_adjacent", ctl(b"BT /F1 14 Tf 72 700 Td (Meh) Tj (met) Tj ( Demir) Tj ET\n", "", None), N, true),
        // Gerçek boşluklarla yazılmış kimlik: boşluklu biçim bulunur, boşluksuz biçimle çakışmaz.
        ("spaced_id_spaced", ctl(b"BT /F1 14 Tf 72 700 Td [(284) -300 (910) -300 (573) -300 (10)] TJ ET\n", "", None), "284 910 573 10", true),
        ("spaced_id_unspaced", ctl(b"BT /F1 14 Tf 72 700 Td [(284) -300 (910) -300 (573) -300 (10)] TJ ET\n", "", None), "28491057310", false),
        ("tj_array", ctl(b"BT /F1 14 Tf 72 700 Td [(Me) -20 (hmet) 30 ( Dem) -10 (ir)] TJ ET\n", "", None), N, true),
        ("tj_gap", ctl(b"BT /F1 14 Tf 72 700 Td [(Mehmet) -300 (Demir)] TJ ET\n", "", None), N, true),
        ("crlf_esc", ctl(&t(b"(Meh\\\r\nmet Demir)"), "", None), N, true),
        ("lf_esc", ctl(&t(b"(Meh\\\nmet Demir)"), "", None), N, true),
        ("upper", ctl(&t(b"(MEHMET DEMIR)"), "", None), N, true),
        ("tr_case", ctl(&t(b"(x)"), "", Some(&format!("<FEFF{}>", hex_of(&utf16be("İSMAİL IŞIK"))))), "İsmail Işık", true),
        ("imgdict", imgdict, N, true),
        ("unknown_filter", ctl(&t(b"(Hicbir sey yok)"), "/Filter /FooDecode", None), N, false),
        ("negative", ctl(&t(b"(Hicbir sey yok)"), "", None), N, false),
    ]
}

#[test]
fn leak_controls_each_encoding() {
    for (name, bytes, needle, want) in controls() {
        if name == "flate" {
            assert!(!has(&bytes, b"Mehmet"), "the Flate control must not expose its text in the raw bytes");
        }
        if name == "unknown_filter" {
            // MuPDF bilinmeyen süzgeçte uyarıyla kısmi veri döndürür: kabul edilmez.
            assert_eq!(file_leaks(&bytes, None, &[needle], true).unwrap_err(), CoreError::RedactVerifyFailed);
            continue;
        }
        assert_eq!(file_leaks(&bytes, None, &[needle], true).unwrap(), want, "{name}");
    }
}

#[test]
fn prefilter_equivalent_to_full_scan() {
    // Küçük bir derlem (tam tarama hata ayıklama derlemesinde yavaş): her denetim dosyası ve iki gerçek dosya; eşleşen ve eşleşmeyen iğneler.
    let wrong = ["Ahmet Yilmaz", "28491057310", "Fiyat Listesi"];
    let mut files = controls().into_iter().map(|(n, b, ..)| (n.to_string(), b)).collect::<Vec<_>>();
    for name in ["redact_hex.pdf", "redact_image_text.pdf"] {
        files.push((name.to_string(), std::fs::read(fixture(name)).unwrap()));
    }
    let needles: Vec<&str> = ["Mehmet Demir", "Müdür Çelik", "Şükrü Işık", "İsmail Işık", "Mehmet"].into_iter().chain(wrong).collect();
    let mut hits = 0;
    for (name, bytes) in &files {
        for needle in &needles {
            let (fast, full) = (file_leaks(bytes, None, &[needle], true), file_leaks(bytes, None, &[needle], false));
            assert_eq!(fast, full, "{name}: {needle}");
            hits += usize::from(full == Ok(true));
        }
    }
    assert!(hits > 10, "the corpus must contain matches, not only misses");
}

#[test]
fn cid_text_control() {
    let dir = Dir::new("cid");
    let bytes = std::fs::read(fixture("redact_xobject.pdf")).unwrap();
    // Identity-H kodlu metin akışta glif numaralarıdır: dosya taraması kördür; arama ve metin çıkarma görür.
    assert!(!file_leaks(&bytes, None, &["Ortak Metin"], true).unwrap());
    let mut ws = open(&fixture("redact_xobject.pdf"), None);
    assert!(!leaks(&fixture("redact_xobject.pdf"), None, "Ortak Metin", Some(0)).is_empty());
    mark(&mut ws, "Ortak Metin", Some(0));
    ws.erase().unwrap();
    let out = dir.path("out.pdf");
    assert!(save_as(&mut ws, &out, false).unwrap().redaction_verified);
    assert!(leaks(&out, None, "Ortak Metin", Some(0)).is_empty());
}

#[test]
fn corrupt_flate_tail_gone_after_save() {
    let dir = Dir::new("flate");
    // Sayfa 2'nin içerik akışı bozuk: geçerli önek, sonra geçersiz blok ve düz bir kuyruk. Sayfa 3 bozuk kuyruklu bir Flate görseli çizer.
    // Sil yalnız 1. sayfayı değiştirir; öbür akışlar son kayıtta ham kopyalanırsa kuyruk dosyada kalırdı.
    let corrupt = zlib_corrupt(&text(b"(Ikinci sayfa)"), b"SECRETNAME-TAIL");
    let content3: &[u8] = b"q 50 0 0 50 72 600 cm /Im0 Do Q\n";
    let bytes = pdf(
        &[
            d("<< /Type /Catalog /Pages 2 0 R >>"),
            d("<< /Type /Pages /Kids [3 0 R 6 0 R 8 0 R] /Count 3 >>"),
            d(&format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] {FONT_RES} /Contents 4 0 R >>")),
            s("", &text(b"(Gizli Kisi 5551)")),
            d(HELV),
            d(&format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] {FONT_RES} /Contents 7 0 R >>")),
            s("/Filter /FlateDecode", &corrupt),
            d("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /XObject << /Im0 10 0 R >> >> /Contents 9 0 R >>"),
            s("", content3),
            s("/Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /FlateDecode", &zlib_corrupt(&[0x80], b"IMGTAIL-SECRET")),
        ],
        "",
    );
    let src = dir.write("in.pdf", &bytes);
    assert!(has(&bytes, b"SECRETNAME-TAIL") && has(&bytes, b"IMGTAIL-SECRET") && has(content3, b"/Im0 Do"));
    let doc = PdfDocument::open(src.to_str().unwrap()).unwrap();
    let decoded = doc.new_indirect(7, 0).unwrap().read_stream().unwrap();
    assert!(!has(&decoded, b"SECRETNAME"), "MuPDF must stop at the invalid block");
    // Olumsuz kontrol: eski seçeneklerle (açmadan, yalnız sıkıştırarak) yazılan dosyada kuyruk kalır.
    let old = dir.path("old.pdf");
    let mut o = mupdf::pdf::document::PdfWriteOptions::default();
    o.set_garbage_level(4).set_compress(true);
    doc.save_with_options(old.to_str().unwrap(), o).unwrap();
    let kept = std::fs::read(&old).unwrap();
    assert!(has(&kept, b"SECRETNAME-TAIL"), "the control must show the old options leak");
    // Görsel için de: yalnız sıkıştırma + görsel ham kopyası (sıkıştırma açık) kuyruğu taşır.
    let mut o = mupdf::pdf::document::PdfWriteOptions::default();
    o.set_garbage_level(4).set_compress(true).set_decompress(true).set_compress_images(true);
    let raw_images = dir.path("raw-images.pdf");
    doc.save_with_options(raw_images.to_str().unwrap(), o).unwrap();
    assert!(has(&std::fs::read(&raw_images).unwrap(), b"IMGTAIL-SECRET"), "the control must show raw image copying leaks the tail");
    let mut ws = open(&src, None);
    mark(&mut ws, "Gizli Kisi 5551", Some(0));
    ws.erase().unwrap();
    let out = dir.path("out.pdf");
    assert!(save_as(&mut ws, &out, false).unwrap().redaction_verified);
    let saved = std::fs::read(&out).unwrap();
    assert!(!has(&saved, b"SECRETNAME-TAIL") && !has(&saved, b"IMGTAIL-SECRET"));
}

#[test]
fn decoded_image_tail_is_scanned() {
    // Silinen dizgi, kalan bir Flate görselinin çözülmüş baytlarında piksel verisinin ardında duruyor (ham baytlarda sıkıştırılmış).
    let dir = Dir::new("image-tail");
    let mut hidden = vec![0x80u8];
    hidden.extend(b"Gizli Kisi 5551");
    let bytes = pdf(
        &[
            d("<< /Type /Catalog /Pages 2 0 R >>"),
            d("<< /Type /Pages /Kids [3 0 R 6 0 R] /Count 2 >>"),
            d(&format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] {FONT_RES} /Contents 4 0 R >>")),
            s("", &text(b"(Gizli Kisi 5551)")),
            d(HELV),
            d("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /XObject << /Im0 8 0 R >> >> /Contents 7 0 R >>"),
            s("", b"q 50 0 0 50 72 600 cm /Im0 Do Q\n"),
            s("/Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /FlateDecode", &zlib_fixed(&hidden)),
        ],
        "",
    );
    assert!(!has(&bytes, b"Gizli Kisi 5551") || bytes.windows(15).filter(|w| *w == b"Gizli Kisi 5551").count() == 1);
    let src = dir.write("in.pdf", &bytes);
    let mut ws = open(&src, None);
    mark(&mut ws, "Gizli Kisi 5551", Some(0));
    ws.erase().unwrap();
    assert_eq!(save_as(&mut ws, &dir.path("out.pdf"), false).unwrap_err(), CoreError::RedactVerifyFailed);
}

#[test]
fn untouched_jpeg_copied_unchanged() {
    let dir = Dir::new("jpeg");
    let jpg = std::fs::read(fixture("quadrants.jpg")).unwrap();
    let bytes = pdf(
        &[
            d("<< /Type /Catalog /Pages 2 0 R >>"),
            d("<< /Type /Pages /Kids [3 0 R 6 0 R] /Count 2 >>"),
            d(&format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] {FONT_RES} /Contents 4 0 R >>")),
            s("", &text(b"(Gizli Kisi 5551)")),
            d(HELV),
            d("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /XObject << /Im0 8 0 R >> >> /Contents 7 0 R >>"),
            s("", b"q 100 0 0 50 72 600 cm /Im0 Do Q
"),
            s("/Type /XObject /Subtype /Image /Width 32 /Height 16 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode", &jpg),
        ],
        "",
    );
    let src = dir.write("in.pdf", &bytes);
    let mut ws = open(&src, None);
    mark(&mut ws, "Gizli Kisi 5551", Some(0));
    ws.erase().unwrap();
    let out = dir.path("out.pdf");
    assert!(save_as(&mut ws, &out, false).unwrap().redaction_verified);
    let d = open_pdf(&out, None);
    let mut found = 0;
    for x in 1..d.xref_len().unwrap() as i32 {
        let Some(o) = d.xref_object(x).unwrap() else { continue };
        if o.is_dict().unwrap() && o.get_dict("Subtype").unwrap().is_some_and(|v| v.is_name().unwrap_or(false) && v.as_name().unwrap() == b"Image") {
            let ind = d.new_indirect(x, 0).unwrap();
            assert_eq!(o.get_dict("Filter").unwrap().unwrap().as_name().unwrap(), b"DCTDecode");
            assert_eq!(ind.read_raw_stream().unwrap(), jpg);
            found += 1;
        }
    }
    assert_eq!(found, 1);
}

#[test]
fn jpx_flate_chain_rejected_with_reason() {
    let dir = Dir::new("jpx");
    let bytes = pdf(
        &[
            d("<< /Type /Catalog /Pages 2 0 R >>"),
            d("<< /Type /Pages /Kids [3 0 R 6 0 R] /Count 2 >>"),
            d(&format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] {FONT_RES} /Contents 4 0 R >>")),
            s("", &text(b"(Gizli Kisi 5551)")),
            d(HELV),
            d("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /XObject << /Im0 8 0 R >> >> /Contents 7 0 R >>"),
            s("", b"q 50 0 0 50 72 600 cm /Im0 Do Q\n"),
            s("/Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter [/FlateDecode /JPXDecode]", b"not-really-a-jpx-stream"),
        ],
        "",
    );
    let src = dir.write("in.pdf", &bytes);
    let mut ws = open(&src, None);
    mark(&mut ws, "Gizli Kisi 5551", Some(0));
    ws.erase().unwrap();
    let out = dir.path("out.pdf");
    let (list, applied) = (ws.list.clone(), ws.applied.len());
    let e = save_as(&mut ws, &out, false).unwrap_err();
    assert_eq!(e, CoreError::RedactUnsupportedImage);
    assert!(!out.exists());
    assert_eq!((ws.list.clone(), ws.applied.len()), (list, applied));
    assert!(!format!("{e}").contains("5551"));
}

/// Bir ya da iki sayfa; katalog ve 1. sayfa aynı XMP akışına (Flate) başvurur. `xmp_text`: XMP içindeki açıklama.
fn xmp_pdf(xmp_text: &str, second_page: bool) -> Vec<u8> {
    let xmp = format!("<x:xmpmeta><dc:description>{xmp_text}</dc:description></x:xmpmeta>");
    let mut objs = vec![
        d("<< /Type /Catalog /Pages 2 0 R /Metadata 6 0 R >>"),
        d(&format!("<< /Type /Pages /Kids [3 0 R{}] /Count {} >>", if second_page { " 7 0 R" } else { "" }, 1 + usize::from(second_page))),
        d(&format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] {FONT_RES} /Contents 4 0 R /Metadata 6 0 R >>")),
        s("", &text(b"(Gizli Kisi 5551)")),
        d(HELV),
        s("/Type /Metadata /Subtype /XML /Filter /FlateDecode", &zlib_fixed(xmp.as_bytes())),
    ];
    if second_page {
        objs.push(d(&format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] {FONT_RES} /Contents 8 0 R >>")));
        objs.push(s("", &text(b"(Gizli Kisi 5551)")));
    }
    pdf(&objs, "")
}

#[test]
fn xmp_rewritten_unfiltered_without_cleanup() {
    let dir = Dir::new("xmp");
    let src = dir.write("in.pdf", &xmp_pdf("Kalan aciklama", false));
    let before = open_pdf(&src, None);
    assert!(before.xref_object(6).unwrap().unwrap().get_dict("Filter").unwrap().is_some());
    let mut ws = open(&src, None);
    mark(&mut ws, "Gizli Kisi 5551", Some(0));
    ws.erase().unwrap();
    let out = dir.path("out.pdf");
    assert!(save_as(&mut ws, &out, false).unwrap().redaction_verified);
    // XMP durur ama süzgeçsiz: ham bayt = çözülmüş bayt (yazıcı XMP'yi açmadan kopyalar).
    let d = open_pdf(&out, None);
    let xmp: Vec<i32> = (1..d.xref_len().unwrap() as i32).filter(|x| d.xref_object(*x).unwrap().is_some_and(|o| crate::produce::is_xml_metadata(&o).unwrap_or(false))).collect();
    assert_eq!(xmp.len(), 1);
    let ind = d.new_indirect(xmp[0], 0).unwrap();
    assert!(d.xref_object(xmp[0]).unwrap().unwrap().get_dict("Filter").unwrap().is_none());
    assert_eq!(ind.read_raw_stream().unwrap(), ind.read_stream().unwrap());
    assert!(has(&ind.read_stream().unwrap(), b"Kalan aciklama"));
}

#[test]
fn no_xml_metadata_stream_after_cleanup() {
    let dir = Dir::new("xmp-clean");
    let src = dir.write("in.pdf", &xmp_pdf("Kalan aciklama", false));
    let mut ws = open(&src, None);
    mark(&mut ws, "Gizli Kisi 5551", Some(0));
    ws.erase().unwrap();
    let out = dir.path("out.pdf");
    assert!(save_as(&mut ws, &out, true).unwrap().redaction_verified);
    let d = open_pdf(&out, None);
    assert!(!has_xmp(&d));
    for x in 1..d.xref_len().unwrap() as i32 {
        if let Some(o) = d.xref_object(x).unwrap() {
            assert!(!o.is_dict().unwrap() || o.get_dict("Metadata").unwrap().is_none(), "object {x} still points at metadata");
        }
    }
    assert!(!has(&std::fs::read(&out).unwrap(), b"xmpmeta"));
}

#[test]
fn allowed_page_sentence_in_xmp_fails() {
    let dir = Dir::new("xmp-allowed");
    // Aynı cümle 2. sayfada işaretlenmedi (sayfa sayımında izinli) ama XMP'de de var: sayfa dışı yer izinli sayılmaz.
    let src = dir.write("in.pdf", &xmp_pdf("Gizli Kisi 5551 notu", true));
    let mut ws = open(&src, None);
    mark(&mut ws, "Gizli Kisi 5551", Some(0));
    ws.erase().unwrap();
    let out = dir.path("out.pdf");
    assert_eq!(save_as(&mut ws, &out, false).unwrap_err(), CoreError::RedactVerifyFailed);
    assert!(!out.exists());
    // Temizlik açıkken XMP gider, 2. sayfadaki cümle kalır: kayıt geçer.
    assert!(save_as(&mut ws, &out, true).unwrap().redaction_verified);
    assert!(!leaks(&out, None, "Gizli Kisi 5551", Some(1)).is_empty());
}


#[test]
fn unknown_filter_stream_does_not_survive_the_save_path() {
    // Sayfa 2'nin içerik akışı bilinmeyen bir süzgeçle (MuPDF çözemez, kısmi/boş veri döndürür); Sil 1. sayfayı değiştirir. Yazıcı bu akışı açıp süzgeçsiz yeniden yazar (kısmi veri dosyada süzgeçli kalmaz); doğrulayıcının kendi reddi `leak_controls_each_encoding` içinde.
    let dir = Dir::new("unknown-filter");
    let bytes = pdf(
        &[
            d("<< /Type /Catalog /Pages 2 0 R >>"),
            d("<< /Type /Pages /Kids [3 0 R 6 0 R] /Count 2 >>"),
            d(&format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] {FONT_RES} /Contents 4 0 R >>")),
            s("", &text(b"(Gizli Kisi 5551)")),
            d(HELV),
            d(&format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] {FONT_RES} /Contents 7 0 R >>")),
            s("/Filter /FooDecode", &text(b"(Ikinci sayfa)")),
        ],
        "",
    );
    let src = dir.write("in.pdf", &bytes);
    let mut ws = open(&src, None);
    mark(&mut ws, "Gizli Kisi 5551", Some(0));
    ws.erase().unwrap();
    let out = dir.path("out.pdf");
    assert!(save_as(&mut ws, &out, false).unwrap().redaction_verified);
    assert!(!has(&std::fs::read(&out).unwrap(), b"FooDecode"));
}

#[test]
fn unloadable_live_object_fails_verification() {
    // xref'te canlı (n) görünen ama yüklenemeyen bir nesne atlanmaz (serbest yuva atlanır).
    let pages = [d("<< /Type /Catalog /Pages 2 0 R >>"), d("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"), d("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 10 10] >>")];
    let build = |last: Obj| {
        let mut objs = pages.iter().map(|o| match o { Obj::D(t) => d(t), Obj::S(a, b) => s(a, b) }).collect::<Vec<_>>();
        objs.push(last);
        pdf(&objs, "")
    };
    assert!(!crate::redact_verify::scan_with_free_for_test(&build(d("<< /Foo (bar) >>"))).unwrap());
    assert_eq!(crate::redact_verify::scan_with_free_for_test(&build(d("<< /Foo (unterminated"))).unwrap_err(), CoreError::RedactVerifyFailed);
}

#[test]
fn late_save_as_failure_restores_the_history_source() {
    // Önceki yola Farklı kaydet; yedek bütçesi var (bellek kopyası kurulacak) ama diske yazma ya da yer değiştirme başarısız olur:
    // kaynaklar, yedek bütçesi, geçmiş ve hedef değişmez.
    for hooks in [Hooks { fail_rename: true, ..Default::default() }, Hooks { fail_sync: true, ..Default::default() }] {
        let dir = Dir::new("late-fail");
        let a = dir.copy("report.pdf", "a.pdf");
        let mut ws = open(&a, None);
        let mut pages = ws.list.clone();
        pages[0] = PageRef { rotation: 90, ..pages[0] };
        ws.apply(pages).unwrap();
        save_as(&mut ws, &dir.path("b.pdf"), false).unwrap();
        let (sources, budget, undo) = (ws.sources.len(), ws.backup_bytes(), ws.history.can_undo());
        let before = std::fs::read(&a).unwrap();
        assert!(ws.save(SaveTarget::As(a.clone()), u64::MAX, &hooks, false, Default::default()).is_err());
        assert_eq!(std::fs::read(&a).unwrap(), before);
        assert_eq!((ws.sources.len(), ws.backup_bytes(), ws.history.can_undo()), (sources, budget, undo));
        assert!(ws.sources[0].bytes.is_none() && ws.sources[0].doc.page_count() == 100, "the disk source must be file-backed again");
    }
}

#[test]
fn failed_placement_and_failed_reopen_fall_back_to_the_memory_copy() {
    // Yer değiştirme başarısız, eski dosya da bozulduğu için yeniden açma başarısız: hazır bellek kopyası kaynağın yerine geçer; geri al çalışır.
    fn break_old_file(path: &Path) {
        std::fs::write(path, b"broken").unwrap();
    }
    let dir = Dir::new("fallback");
    let a = dir.copy("report.pdf", "a.pdf");
    let mut ws = open(&a, None);
    let mut pages = ws.list.clone();
    pages[0] = PageRef { rotation: 90, ..pages[0] };
    ws.apply(pages).unwrap();
    save_as(&mut ws, &dir.path("b.pdf"), false).unwrap();
    let hooks = Hooks { fail_rename: true, before_restore: Some(break_old_file), ..Default::default() };
    assert_eq!(ws.save(SaveTarget::As(a.clone()), u64::MAX, &hooks, false, Default::default()).unwrap_err(), CoreError::Locked);
    assert!(ws.undo().is_some(), "the history must survive");
    let shot = render_page(&ws);
    assert!(pixel_range(&shot, r(0., 0., shot.0 as f32, shot.1 as f32)).0 < 200, "the restored page must not be blank");
}

#[test]
fn rejected_save_as_with_backup_room_keeps_sources_and_budget() {
    let dir = Dir::new("release-room");
    let a = dir.copy("report.pdf", "a.pdf");
    let mut ws = open(&a, None);
    let mut pages = ws.list.clone();
    pages[0] = PageRef { rotation: 90, ..pages[0] };
    ws.apply(pages).unwrap();
    save_as(&mut ws, &dir.path("b.pdf"), false).unwrap();
    mark(&mut ws, "Lorem ipsum", Some(0));
    ws.erase().unwrap();
    let (sources, budget, undo) = (ws.sources.len(), ws.backup_bytes(), ws.history.can_undo());
    let before = std::fs::read(&a).unwrap();
    let hooks = Hooks { leak_redacted: true, ..Default::default() };
    assert_eq!(ws.save(SaveTarget::As(a.clone()), u64::MAX, &hooks, false, Default::default()).unwrap_err(), CoreError::RedactVerifyFailed);
    assert_eq!(std::fs::read(&a).unwrap(), before);
    assert_eq!((ws.sources.len(), ws.backup_bytes(), ws.history.can_undo()), (sources, budget, undo));
    assert!(ws.sources[0].bytes.is_none(), "the disk source must not be replaced by a memory copy before verification");
}

/// İlk görsel (en büyük akış): (genişlik, yükseklik, çözülmüş örnekler).
fn first_image(path: &Path) -> (usize, usize, Vec<u8>) {
    let d = open_pdf(path, None);
    let mut best: Option<(usize, usize, Vec<u8>)> = None;
    for x in 1..d.xref_len().unwrap() as i32 {
        let Some(o) = d.xref_object(x).unwrap() else { continue };
        if !o.is_dict().unwrap() || o.get_dict("Width").unwrap().is_none() || o.get_dict("ColorSpace").unwrap().is_none() {
            continue;
        }
        let (w, h) = (o.get_dict("Width").unwrap().unwrap().as_int().unwrap() as usize, o.get_dict("Height").unwrap().unwrap().as_int().unwrap() as usize);
        let data = d.new_indirect(x, 0).unwrap().read_stream().unwrap();
        if best.as_ref().is_none_or(|b| data.len() > b.2.len()) {
            best = Some((w, h, data));
        }
    }
    best.expect("an image")
}

#[test]
fn image_pixels_are_erased_in_the_saved_image_data() {
    // Kaplamadan bağımsız: kaydedilen görselin kendi örnekleri. Alanın içi (görselin sol yarısı) beyaz, dışı (sağ yarı) özgünle aynı.
    let dir = Dir::new("image-data");
    let out = dir.path("out.pdf");
    let mut ws = open(&fixture("redact_image_text.pdf"), None);
    ws.apply_draft(DraftOp::Add(vec![(0, r(72., 100., 110., 40.), Fill::White)])).unwrap();
    ws.erase().unwrap();
    assert!(save_as(&mut ws, &out, false).unwrap().redaction_verified);
    let (w, h, before) = first_image(&fixture("redact_image_text.pdf"));
    let (w2, h2, after) = first_image(&out);
    assert_eq!((w, h, before.len()), (w2, h2, after.len()));
    let n = before.len() / (w * h);
    let at = |data: &[u8], x: usize, y: usize| data[(y * w + x) * n..(y * w + x + 1) * n].to_vec();
    let (mut dark_before, mut changed_right) = (0, 0);
    for y in 2..h - 2 {
        for x in 2..w / 2 - 2 {
            dark_before += usize::from(at(&before, x, y).iter().any(|v| *v < 128));
            assert!(at(&after, x, y).iter().all(|v| *v == 255), "pixel ({x},{y}) inside the area must be white");
        }
        for x in w / 2 + 2..w - 2 {
            changed_right += usize::from(at(&before, x, y) != at(&after, x, y));
        }
    }
    assert!(dark_before > 0, "the fixture must have dark text pixels in the area");
    assert_eq!(changed_right, 0, "pixels outside the area must stay as they were");
}

// ---------------------------------------------------------------- ölçümler

#[test]
#[ignore = "ölçüm: cargo test -p pdf-core save_100_pages -j 2 --release -- --ignored --nocapture"]
fn save_100_pages_timing() {
    use std::time::Instant;
    let dir = Dir::new("timing");
    let mut ws = open(&fixture("redact_100.pdf"), None);
    let t = Instant::now();
    let items: Vec<_> = mark(&mut ws, "Mehmet Demir", None);
    assert_eq!(items.len(), 100);
    mark(&mut ws, "28491057310", None);
    let marked = t.elapsed();
    let t = Instant::now();
    ws.erase().unwrap();
    let erased = t.elapsed();
    let out = dir.path("out.pdf");
    let t = Instant::now();
    let outcome = save_as(&mut ws, &out, true).unwrap();
    let saved = t.elapsed();
    assert!(outcome.redaction_verified);
    let bytes = std::fs::read(&out).unwrap();
    let t = Instant::now();
    // Silinmeyen IBAN ve e-posta dosyada kalır (bulunur): yalnız süre ölçülür; silinen iki dizgi bulunmamalı.
    let found = file_leaks(&bytes, None, &["Mehmet Demir", "28491057310"], true).unwrap();
    let _ = file_leaks(&bytes, None, &["TR330006100519786457841326", "mehmet.demir@eposta.org"], true).unwrap();
    let scan = t.elapsed();
    assert!(!found);
    let t = Instant::now();
    let _ = file_leaks(&bytes, None, &["Mehmet Demir"], false).unwrap();
    let scan_full = t.elapsed();
    println!("save_100: mark {marked:?}, Sil {erased:?}, save (build+write+verify, clean_metadata) {saved:?}; stream/raw scan of 4 needles (2 erased, 2 kept) with prefilter {scan:?}; one needle without prefilter {scan_full:?}");
}

/// JPEG boyutu bedeli: `JPEG_COST_FILE` taranmış bir PDF'in yolu; ilk sayfalarında silme var, sonrakilerde yok.
#[test]
#[ignore = "ölçüm: JPEG_COST_FILE=<pdf> cargo test -p pdf-core jpeg_size_cost -j 2 --release -- --ignored --nocapture"]
fn jpeg_size_cost() {
    use std::time::Instant;
    let Ok(path) = std::env::var("JPEG_COST_FILE") else { return };
    let dir = Dir::new("jpeg");
    let src = PathBuf::from(&path);
    let count = |p: &Path| -> (usize, usize, usize) {
        let d = open_pdf(p, None);
        let (mut dct, mut flate, mut other) = (0, 0, 0);
        for x in 1..d.xref_len().unwrap() as i32 {
            let Some(o) = d.xref_object(x).unwrap() else { continue };
            if !o.is_dict().unwrap() || !o.get_dict("Subtype").unwrap().is_some_and(|s| s.is_name().unwrap_or(false) && s.as_name().unwrap() == b"Image") {
                continue;
            }
            let f = o.get_dict("Filter").unwrap().map(|f| f.to_string()).unwrap_or_default();
            if f.contains("DCT") {
                dct += 1;
            } else if f.contains("Flate") {
                flate += 1;
            } else {
                other += 1;
            }
        }
        (dct, flate, other)
    };
    let plain = dir.path("plain.pdf");
    let mut ws = open(&src, None);
    let t = Instant::now();
    ws.save(SaveTarget::As(plain.clone()), u64::MAX, &Hooks::default(), false, Default::default()).unwrap();
    let plain_time = t.elapsed();
    let pages = ws.info().page_count;
    let erased_pages = (pages / 3).max(1);
    for p in 0..erased_pages {
        ws.apply_draft(DraftOp::Add(vec![(p, r(100., 100., 200., 60.), Fill::White)])).unwrap();
    }
    ws.erase().unwrap();
    let out = dir.path("out.pdf");
    let t = Instant::now();
    ws.save(SaveTarget::As(out.clone()), u64::MAX, &Hooks::default(), false, Default::default()).unwrap();
    let redacted_time = t.elapsed();
    println!("source {} bytes ({pages} pages, erased on {erased_pages}); images (DCT, Flate, other): {:?}", std::fs::metadata(&src).unwrap().len(), count(&src));
    println!("plain save   {} bytes in {plain_time:?}; images {:?}", std::fs::metadata(&plain).unwrap().len(), count(&plain));
    println!("redacted save {} bytes in {redacted_time:?}; images {:?}", std::fs::metadata(&out).unwrap().len(), count(&out));
}

#[test]
fn flattened_save_honours_clean_metadata() {
    let dir = Dir::new("flat-clean");
    for (clean, name) in [(true, "clean.pdf"), (false, "kept.pdf")] {
        let out = dir.path(name);
        let mut ws = open(&fixture("redact_personal.pdf"), None);
        mark(&mut ws, "28491057310", Some(0));
        ws.erase().unwrap();
        ws.save_flattened(out.clone(), clean).unwrap();
        let d = open_pdf(&out, None);
        assert_eq!(d.trailer().unwrap().get_dict("Info").unwrap().is_none(), clean);
        assert_eq!(has_xmp(&d), !clean);
    }
}

/// İki sayfa: 1. sayfada "Ad Soyad: Mehmet Demir", 2. sayfada `second`; isteğe bağlı belge bilgisi başlığı ve yer imi.
fn label_ws(dir: &Dir, second: &str, info_title: Option<&str>, bookmark: Option<&str>) -> Workspace {
    names_ws(dir, "Ad Soyad: Mehmet Demir", second, info_title, bookmark, "", vec![])
}

/// `label_ws`'in genel hali: 1. sayfadaki `first` silinir; `catalog`: katalog girdileri, `extra`: 8. nesneden başlayan ek nesneler.
fn names_ws(dir: &Dir, first: &str, second: &str, info_title: Option<&str>, bookmark: Option<&str>, catalog: &str, extra: Vec<Obj>) -> Workspace {
    let trailer = info_title.map(|t| format!("/Info << /Title ({t}) >>")).unwrap_or_default();
    let mut objs = vec![
        d(&format!("<< /Type /Catalog /Pages 2 0 R {catalog} >>")),
        d("<< /Type /Pages /Kids [3 0 R 6 0 R] /Count 2 >>"),
        d(&format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] {FONT_RES} /Contents 4 0 R >>")),
        s("", &text(format!("({first})").as_bytes())),
        d(HELV),
        d(&format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] {FONT_RES} /Contents 7 0 R >>")),
        s("", &text(format!("({second})").as_bytes())),
    ];
    objs.extend(extra);
    let src = dir.write("in.pdf", &pdf(&objs, &trailer));
    let src = match bookmark {
        Some(title) => {
            let mut doc = PdfDocument::open(src.to_str().unwrap()).unwrap();
            doc.set_outlines(&[mupdf::Outline { title: title.into(), uri: Some("https://example.com/x".into()), dest: None, down: vec![] }]).unwrap();
            let with = dir.path("with.pdf");
            doc.save(with.to_str().unwrap()).unwrap();
            with
        }
        None => src,
    };
    let mut ws = open(&src, None);
    mark(&mut ws, first, Some(0));
    ws.erase().unwrap();
    ws
}

#[test]
fn name_tokens_are_checked_off_page_even_when_visible_elsewhere() {
    // Alan etiket + ad; ad yalnız yer iminde ya da belge bilgisinde kalmış: bütün dizgi eşleşmez ama sözcük eşleşir.
    for (tag, info, bookmark) in [("bookmark", None, Some("Mehmet Demir dilekcesi")), ("info", Some("Mehmet"), None)] {
        let dir = Dir::new(&format!("tok-{tag}"));
        let mut ws = label_ws(&dir, "Merhaba dunya", info, bookmark);
        assert_eq!(save_as(&mut ws, &dir.path("out.pdf"), false).unwrap_err(), CoreError::RedactVerifyFailed, "{tag}");
    }
    // Belge bilgisi temizlenince (yer imi yok) geçer.
    let dir = Dir::new("tok-info-clean");
    let mut ws = label_ws(&dir, "Merhaba dunya", Some("Mehmet"), None);
    assert!(save_as(&mut ws, &dir.path("out.pdf"), true).unwrap().redaction_verified);
    // Ad başka sayfada görünse de yer imindeki eşleşme kaydı engeller.
    let dir = Dir::new("tok-visible");
    let mut ws = label_ws(&dir, "Mehmet Demir imza", None, Some("Mehmet Demir dilekcesi"));
    assert_eq!(save_as(&mut ws, &dir.path("out.pdf"), false).unwrap_err(), CoreError::RedactVerifyFailed);
}

#[test]
fn save_as_after_removing_one_of_two_erased_pages_cleans_its_metadata() {
    let dir = Dir::new("removed-one-of-two");
    let removed = "Gizli Kisi 5551";
    let remaining = "Diger Kisi 7777";
    let xml = format!("<description>{removed}</description>");
    let mut ws = names_ws(&dir, removed, remaining, Some(removed), None, "/Metadata 8 0 R",
        vec![s("/Type /Metadata /Subtype /XML", xml.as_bytes())]);
    mark(&mut ws, remaining, Some(1));
    ws.erase().unwrap();
    assert_eq!(ws.info().redacted, 2);
    ws.apply(vec![ws.list[1]]).unwrap();
    assert_eq!(ws.info().redacted, 1);
    let out = dir.path("out.pdf");
    let saved = save_as(&mut ws, &out, false).unwrap();
    for text in [removed, remaining] {
        assert!(leaks(&out, None, text, None).is_empty());
    }
    let doc = open_pdf(&out, None);
    assert!(doc.trailer().unwrap().get_dict("Info").unwrap().is_none());
    assert!(!has_xmp(&doc));
    assert!(saved.redaction_verified && saved.history_cleared && !saved.info.can_undo);
    assert_eq!(saved.info.redacted, 0);
    assert!(!ws.has_unsaved_erasures());
}

#[test]
fn save_as_after_removing_erased_page_checks_bookmarks_and_attachment_descriptions() {
    for kind in ["bookmark", "attachment"] {
        let dir = Dir::new(kind);
        let mut ws = if kind == "bookmark" {
            label_ws(&dir, "Mehmet Demir imza", None, Some("Mehmet Demir dilekcesi"))
        } else {
            info_ws(&dir, "direct_filespec")
        };
        ws.apply(vec![ws.list[1]]).unwrap();
        let out = dir.path("out.pdf");
        assert_eq!(save_as(&mut ws, &out, false).unwrap_err(), CoreError::RedactVerifyFailed);
        assert!(!out.exists());
        assert_eq!(ws.info().redacted, 0);
        assert!(ws.has_unsaved_erasures());
    }
}

#[test]
fn explicit_empty_write_request_cannot_skip_redaction_verification() {
    let dir = Dir::new("empty-records");
    let mut ws = info_ws(&dir, "direct_filespec");
    let target = dir.path("out.pdf");
    let req = crate::produce::WriteRequest {
        merge: false,
        options: Default::default(),
        pages: ws.list.clone(), target: target.clone(), keep_encryption: true,
        outline: crate::produce::OutlinePolicy::Remap, allow_replace: false,
        marks: None, fields: None, flatten: false, redactions: Some(Default::default()), clean_metadata: false,
        page_info: None,
    };
    assert_eq!(ws.write(req).unwrap_err(), CoreError::RedactVerifyFailed);
    assert!(!target.exists());
}

#[test]
fn letter_inside_erased_area_is_rejected() {
    let lines = Workspace::open(fixture("redact_personal.pdf"), None).unwrap().page_text(0).unwrap();
    let all = r(0., 0., 595., 842.);
    assert!(crate::redact::letter_in_rects(&lines, &[all]));
    assert!(!crate::redact::letter_in_rects(&lines, &[]));
    assert!(!crate::redact::letter_in_rects(&lines, &[r(0., 0., 1., 1.)]));
    // Kayıtta alan bir harfi kapsıyorsa kayıt doğrulaması reddeder (silme sonrası harf kalmış gibi).
    let dir = Dir::new("letter-in-rect");
    let mut ws = open(&fixture("redact_personal.pdf"), None);
    mark(&mut ws, "28491057310", Some(0));
    ws.erase().unwrap();
    assert!(!ws.applied[0].rects.is_empty());
    std::sync::Arc::make_mut(&mut ws.applied)[0].rects.push(all);
    assert_eq!(save_as(&mut ws, &dir.path("out.pdf"), false).unwrap_err(), CoreError::RedactVerifyFailed);
}

#[test]
fn page_extract_with_erasures_cleans_metadata() {
    let dir = Dir::new("extract-meta");
    let mut ws = label_ws(&dir, "Merhaba dunya", Some("Mehmet Demir"), None);
    let pages = vec![ws.list[0]];
    let (path, _) = ws.extract(pages, &dir.0, "parca").unwrap();
    assert!(leaks(&path, None, "Mehmet Demir", None).is_empty());
}

#[test]
fn untouched_pages_only_export_cleans_metadata_and_verifies() {
    // Silme yalnız 1. sayfada; yalnız silinmemiş 2. sayfa dışa aktarılsa da belge bilgisi temizlenir.
    let dir = Dir::new("untouched-meta");
    let mut ws = label_ws(&dir, "Merhaba dunya", Some("Mehmet Demir"), None);
    let second = ws.list[1];
    assert!(ws.source_redactions(&[second]).is_some());
    let (path, _) = ws.extract(vec![second], &dir.0, "parca").unwrap();
    assert!(leaks(&path, None, "Mehmet Demir", None).is_empty());
    let rep = ws.split(vec![vec![1]], &dir.0, "bolum", None);
    assert!(rep.failed.is_none());
    assert!(leaks(&rep.written[0], None, "Mehmet Demir", None).is_empty());
    // Doğrulama da çalışır: ek dosya tanımındaki silinmiş cümle (temizlik silmez) yalnız silinmemiş sayfayı dışa aktarırken de reddedilir.
    let dir = Dir::new("untouched-verify");
    let mut ws = info_ws(&dir, "direct_filespec");
    let second = ws.list[1];
    assert_eq!(ws.extract(vec![second], &dir.0, "parca").unwrap_err(), CoreError::RedactVerifyFailed);
    let rep = ws.split(vec![vec![1]], &dir.0, "bolum", None);
    assert_eq!(rep.failed.map(|f| f.1), Some(CoreError::RedactVerifyFailed));
}

#[test]
fn foreign_pages_only_extract_cleans_and_verifies_the_metadata_donor() {
    let dir = Dir::new("extract-foreign-meta");
    let removed = "Gizli Kisi 5551";
    let xml = format!("<description>{removed}</description>");
    let mut ws = names_ws(&dir, removed, "Merhaba dunya", Some(removed), None, "/Metadata 8 0 R",
        vec![s("/Type /Metadata /Subtype /XML", xml.as_bytes())]);
    let source = ws.add_source(fixture("report.pdf"), None).unwrap().source;
    let foreign = PageRef { source, page: 0, rotation: 0 };
    ws.apply([ws.list.as_slice(), &[foreign]].concat()).unwrap();
    assert_eq!(ws.base_source(&[foreign]), ws.primary as u32);
    let (path, _) = ws.extract(vec![foreign], &dir.0, "parca").unwrap();
    assert!(leaks(&path, None, removed, None).is_empty());
    let doc = open_pdf(&path, None);
    assert_eq!(doc.page_count().unwrap(), 1);
    assert!(doc.trailer().unwrap().get_dict("Info").unwrap().is_none());
    assert!(!has_xmp(&doc));
    assert!(ws.has_unsaved_erasures());

    let dir = Dir::new("extract-foreign-attachment");
    let mut ws = info_ws(&dir, "direct_filespec");
    let source = ws.add_source(fixture("report.pdf"), None).unwrap().source;
    let foreign = PageRef { source, page: 0, rotation: 0 };
    ws.apply([ws.list.as_slice(), &[foreign]].concat()).unwrap();
    assert_eq!(ws.extract(vec![foreign], &dir.0, "parca").unwrap_err(), CoreError::RedactVerifyFailed);
}

#[test]
fn tokens_match_whole_words_only() {
    // Görünen "Johnson" silinen "John" sözcüğünü aklamaz: yer iminde "John" kalmışsa kayıt reddedilir.
    let dir = Dir::new("tok-johnson-visible");
    let mut ws = names_ws(&dir, "Ad: John Smith", "Johnson ofis", None, Some("John dilekcesi"), "", vec![]);
    assert_eq!(save_as(&mut ws, &dir.path("out.pdf"), false).unwrap_err(), CoreError::RedactVerifyFailed);
    // İlgisiz "Johnson" yer imi silinen "John" için sızıntı sayılmaz.
    let dir = Dir::new("tok-johnson-bookmark");
    let mut ws = names_ws(&dir, "Ad: John Smith", "Merhaba dunya", None, Some("Johnson Controls"), "", vec![]);
    assert!(save_as(&mut ws, &dir.path("out.pdf"), false).unwrap().redaction_verified);
    // Ayrışık "İ" (I + U+0307) önce birleştirilir, sonra bölünür: sözcük düşmez.
    assert_eq!(crate::redact_find::word_tokens("I\u{307}pek Yilmaz"), ["\u{130}pek", "Yilmaz"]);
    let dir = Dir::new("tok-decomposed");
    let mut ws = names_ws(&dir, "Ad: Ipek Yilmaz", "Merhaba dunya", None, Some("ipek defteri"), "", vec![]);
    std::sync::Arc::make_mut(&mut ws.applied)[0].removed = vec!["I\u{307}pek Yilmaz".into()];
    assert_eq!(save_as(&mut ws, &dir.path("out.pdf"), false).unwrap_err(), CoreError::RedactVerifyFailed);
}

#[test]
fn tokens_ignore_pdf_and_xml_syntax() {
    // "Type: confidential": `/Type /Filespec` söz dizimi ve "Description": `<dc:description>` öğe adı sızıntı sayılmaz.
    let dir = Dir::new("tok-syntax-pdf");
    let mut ws = names_ws(&dir, "Type: confidential", "Merhaba dunya", None, None, "/AF [8 0 R]", vec![d("<< /Type /Filespec /UF (a.txt) /Desc (not) >>")]);
    assert!(save_as(&mut ws, &dir.path("out.pdf"), false).unwrap().redaction_verified);
    let xmp = |value: &str| {
        let body = format!("<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF><rdf:Description><dc:description>{value}</dc:description></rdf:Description></rdf:RDF></x:xmpmeta>");
        vec![s("/Type /Metadata /Subtype /XML", body.as_bytes())]
    };
    let dir = Dir::new("tok-syntax-xmp");
    let mut ws = names_ws(&dir, "Description of work", "Merhaba dunya", None, None, "/Metadata 8 0 R", xmp("hello"));
    assert!(save_as(&mut ws, &dir.path("out.pdf"), false).unwrap().redaction_verified);
    // Değerde gerçek sızıntı: reddedilir.
    let dir = Dir::new("tok-value-xmp");
    let mut ws = names_ws(&dir, "Description of work", "Merhaba dunya", None, None, "/Metadata 8 0 R", xmp("Work notes"));
    assert_eq!(save_as(&mut ws, &dir.path("out.pdf"), false).unwrap_err(), CoreError::RedactVerifyFailed);
    let dir = Dir::new("tok-value-spec");
    let mut ws = names_ws(&dir, "Type: confidential", "Merhaba dunya", None, None, "/AF [8 0 R]", vec![d("<< /Type /Filespec /UF (a.txt) /Desc (Confidential) >>")]);
    assert_eq!(save_as(&mut ws, &dir.path("out.pdf"), false).unwrap_err(), CoreError::RedactVerifyFailed);
}

#[test]
fn ligature_continuation_does_not_count_as_a_letter_in_the_rect() {
    use crate::text::{TextChar, TextLine};
    use crate::{PointPt, QuadPt};
    let quad = |x0: f32, x1: f32| QuadPt { ul: PointPt { x: x0, y: 0. }, ur: PointPt { x: x1, y: 0. }, ll: PointPt { x: x0, y: 10. }, lr: PointPt { x: x1, y: 10. } };
    // "ﬁ": f (10..20) ve devam harfi i, sıfır genişlikli, sağ kenarda (x=20).
    let ligature = |extra: Option<TextChar>| TextLine { chars: [TextChar { c: 'f', synthetic: false, quad: quad(10., 20.) }, TextChar { c: 'i', synthetic: false, quad: quad(20., 20.) }].into_iter().chain(extra).collect() };
    let beside = r(20., 0., 20., 10.); // harfin hemen yanında: devam noktası bu alanın kenarında
    assert!(!crate::redact::letter_in_rects(&[ligature(None)], &[beside]));
    // Alanın içinde duran gerçek sıfır genişlikli harf yine yakalanır.
    assert!(crate::redact::letter_in_rects(&[ligature(Some(TextChar { c: 'x', synthetic: false, quad: quad(30., 30.) }))], &[beside]));
    // Harfin kendisi alandaysa devam harfi de onunla sayılır.
    assert!(crate::redact::letter_in_rects(&[ligature(None)], &[r(5., 0., 10., 10.)]));
}

#[test]
fn text_added_over_an_erased_area_does_not_fail_the_rect_check() {
    use crate::{FontName, Mark, MarkOp, Rgb};
    for flatten in [false, true] {
        let dir = Dir::new(&format!("textbox-{flatten}"));
        let mut ws = open(&fixture("redact_personal.pdf"), None);
        let hits = mark(&mut ws, "28491057310", Some(0));
        ws.erase().unwrap();
        let rect = hits[0].1;
        let text_box = Mark::TextBox { rect, text: "ZZZZ".into(), font: FontName::Arial, original: None, bake: false, size: 10., bold: false, italic: false, color: Rgb(0, 0, 200), upright: 0 };
        ws.apply_mark(0, MarkOp::Add(text_box)).unwrap();
        let out = dir.path("out.pdf");
        if flatten {
            ws.save_flattened(out.clone(), false).unwrap();
        } else {
            assert!(save_as(&mut ws, &out, false).unwrap().redaction_verified);
        }
        assert!(leaks(&out, None, "28491057310", None).is_empty());
        // Özgün bir harf alan içinde kalmışsa (kayıtta alan büyütülmüş) iki kipte de hâlâ reddedilir.
        let mut ws = open(&fixture("redact_personal.pdf"), None);
        mark(&mut ws, "28491057310", Some(0));
        ws.erase().unwrap();
        std::sync::Arc::make_mut(&mut ws.applied)[0].rects.push(r(0., 0., 595., 842.));
        let again = dir.path("again.pdf");
        let err = if flatten { ws.save_flattened(again, false).unwrap_err() } else { save_as(&mut ws, &again, false).unwrap_err() };
        assert_eq!(err, CoreError::RedactVerifyFailed);
    }
}

const ACCESSIBILITY_KEYS: [&str; 4] = ["ActualText", "Alt", "E", "T"];

fn save_tagged_redaction(tag: &str, area: RectPt) -> (Dir, PdfDocument) {
    let dir = Dir::new(tag);
    let input = dir.copy("redact_actualtext.pdf", "in.pdf");
    let mut ws = open(&input, None);
    ws.apply_draft(DraftOp::Add(vec![(0, area, Fill::White)])).unwrap();
    ws.erase().unwrap();
    let out = dir.path("out.pdf");
    assert!(save_as(&mut ws, &out, false).unwrap().redaction_verified);
    let doc = open_pdf(&out, None);
    (dir, doc)
}

fn assert_structure_accessibility(doc: &PdfDocument, index: i32, present: bool) {
    let root = doc.catalog().unwrap().get_dict("StructTreeRoot").unwrap().unwrap();
    let entry = root.get_dict("K").unwrap().unwrap().get_array(index).unwrap().unwrap();
    for key in ACCESSIBILITY_KEYS {
        assert_eq!(entry.get_dict(key).unwrap().is_some(), present, "entry {index}, key {key}");
    }
}

fn assert_only_span_accessibility(doc: &PdfDocument, kept: &str) {
    let page = doc.find_page(0).unwrap();
    let contents = page.get_dict("Contents").unwrap().unwrap();
    let data = if contents.is_stream().unwrap() {
        contents.read_stream().unwrap()
    } else {
        (0..contents.len().unwrap() as i32).flat_map(|i| contents.get_array(i).unwrap().unwrap().read_stream().unwrap()).collect()
    };
    let resources = page.get_dict_inheritable("Resources").unwrap().unwrap();
    let properties = resources.get_dict("Properties").unwrap();
    for key in ACCESSIBILITY_KEYS {
        let name = format!("/{key}");
        let inline = data.windows(name.len() + 1).enumerate().filter_map(|(i, bytes)| {
            let after = bytes[name.len()];
            (bytes.starts_with(name.as_bytes()) && (after.is_ascii_whitespace() || matches!(after, b'(' | b'<')))
                .then(|| &data[i + name.len()..])
        }).collect::<Vec<_>>();
        let named = properties.as_ref().into_iter().flat_map(|dict| {
            (0..dict.dict_len().unwrap() as i32).filter_map(|i| dict.get_dict_val(i).unwrap().unwrap().get_dict(key).unwrap())
        }).collect::<Vec<_>>();
        assert_eq!(inline.len() + named.len(), 1, "retained key {key}");
        assert!(
            inline.iter().any(|bytes| bytes.trim_ascii_start().strip_prefix(b"(").is_some_and(|v| v.starts_with(kept.as_bytes()))) ||
                named.iter().any(|value| value.as_bytes().unwrap().starts_with(kept.as_bytes())),
            "unrelated key {key} for {kept}",
        );
    }
}

#[test]
fn actualtext_partial_erase_strips_span_properties() {
    let (_dir, doc) = save_tagged_redaction("actual-partial", r(72., 131., 8., 15.));
    assert_structure_accessibility(&doc, 0, false);
    assert_structure_accessibility(&doc, 1, true);
}

#[test]
fn actualtext_full_span_erase_strips() {
    let (_dir, doc) = save_tagged_redaction("actual-full", r(71., 171., 27., 16.));
    assert_structure_accessibility(&doc, 1, false);
    assert_structure_accessibility(&doc, 0, true);
}

#[test]
fn actualtext_inline_without_mcid_strips() {
    let (_dir, doc) = save_tagged_redaction("actual-inline", r(72., 211., 8., 15.));
    assert_only_span_accessibility(&doc, "Adli");
    assert_structure_accessibility(&doc, 0, true);
}

#[test]
fn textonly_actualtext_erase_leaves_no_old_value_in_output() {
    let dir = Dir::new("textonly-actualtext");
    let mut ws = open(&fixture("redact_actualtext.pdf"), None);
    ws.apply_draft(DraftOp::Add(vec![(0, r(72., 211., 8., 15.), Fill::TextOnly)])).unwrap();
    ws.erase().unwrap();
    let out = dir.path("out.pdf");
    assert!(save_as(&mut ws, &out, false).unwrap().redaction_verified);
    assert!(leaks(&out, None, "Satir ici", None).is_empty());
    assert_only_span_accessibility(&open_pdf(&out, None), "Adli");
}

#[test]
fn actualtext_named_properties_strips() {
    let (_dir, doc) = save_tagged_redaction("actual-named", r(72., 251., 8., 15.));
    assert_only_span_accessibility(&doc, "Satir ici");
}

#[test]
fn actualtext_alt_mismatch_still_strips() {
    let (_dir, doc) = save_tagged_redaction("actual-mismatch", r(72., 291., 8., 15.));
    assert_structure_accessibility(&doc, 2, false);
    assert_structure_accessibility(&doc, 0, true);
}

#[test]
fn actualtext_unrelated_alt_kept() {
    let (_dir, doc) = save_tagged_redaction("actual-unrelated", r(72., 131., 8., 15.));
    assert_structure_accessibility(&doc, 0, false);
    assert_structure_accessibility(&doc, 2, true);
    let root = doc.catalog().unwrap().get_dict("StructTreeRoot").unwrap().unwrap();
    let alt = root.get_dict("K").unwrap().unwrap().get_array(2).unwrap().unwrap().get_dict("Alt").unwrap().unwrap();
    assert_eq!(alt.as_bytes().unwrap(), b"Farkli aciklama");
}

#[test]
fn actualtext_repeat_on_other_page_kept() {
    let (_dir, doc) = save_tagged_redaction("actual-repeat", r(71., 171., 27., 16.));
    assert_structure_accessibility(&doc, 1, false);
    assert_structure_accessibility(&doc, 3, true);
    assert!(!doc.load_page(1).unwrap().search("Ada", 1).unwrap().is_empty());
}

fn assert_tagged_text_absent_after_erase(
    dir: &Dir, input: &Path, area: RectPt, removed: &[&str], kept: &[&str],
) {
    let mut ws = open(input, None);
    ws.apply_draft(DraftOp::Add(vec![(0, area, Fill::White)])).unwrap();
    ws.erase().unwrap();
    let recovery = dir.path("recovery.pdf");
    ws.write_recovery(&recovery).unwrap();
    let saved = dir.path("out.pdf");
    assert!(save_as(&mut ws, &saved, false).unwrap().redaction_verified);
    for output in [saved, recovery] {
        for needle in removed {
            assert!(leaks(&output, None, needle, None).is_empty(), "{needle}");
        }
        for needle in kept {
            assert!(!leaks(&output, None, needle, None).is_empty(), "{needle}");
        }
    }
}

#[test]
fn actualtext_and_alt_removed_from_structure_ancestors() {
    let dir = Dir::new("actual-ancestors");
    let input = dir.write("in.pdf", &pdf(&[
        d("<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 5 0 R >>"),
        d("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
        d(&format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /StructParents 0 /Contents 4 0 R /Resources << {TEXT_FONT_RES} >> >>")),
        s("", b"/Span << /MCID 0 >> BDC BT /F1 14 Tf 72 700 Td (Gizli) Tj ET EMC /Span << /MCID 1 >> BDC BT /F1 14 Tf 72 650 Td (Public) Tj ET EMC"),
        d("<< /Type /StructTreeRoot /K [6 0 R 9 0 R] /ParentTree << /Nums [0 [8 0 R 9 0 R]] >> >>"),
        d("<< /Type /StructElem /S /Figure /P 5 0 R /K 7 0 R /Alt (Figure alternate) >>"),
        d("<< /Type /StructElem /S /P /P 6 0 R /K 10 0 R /ActualText (Paragraph alternate) >>"),
        d("<< /Type /StructElem /S /Span /P 10 0 R /Pg 3 0 R /K 0 >>"),
        d("<< /Type /StructElem /S /Span /P 5 0 R /Pg 3 0 R /K 1 /Alt (Unrelated alternate) >>"),
        d("<< /Type /StructElem /P 7 0 R /K 8 0 R >>"),
    ], ""));
    assert_tagged_text_absent_after_erase(
        &dir, &input, r(70., 130., 60., 20.), &["Gizli", "Figure alternate", "Paragraph alternate"], &["Unrelated alternate"],
    );
}

#[test]
fn cyclic_or_overlong_structure_ancestors_refuse_erase() {
    for (tag, depth, end) in [("cycle", 3, 7), ("deep", 65, 5)] {
        let dir = Dir::new(tag);
        let mut objects = vec![
            d("<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 5 0 R >>"),
            d("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
            d(&format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /StructParents 0 /Contents 4 0 R /Resources << {TEXT_FONT_RES} >> >>")),
            s("", b"/Span << /MCID 0 >> BDC BT /F1 14 Tf 72 700 Td (Gizli) Tj ET EMC"),
            d(&format!("<< /Type /StructTreeRoot /K {} 0 R /ParentTree << /Nums [0 [6 0 R]] >> >>", 6 + depth)),
            d("<< /Type /StructElem /S /Span /P 7 0 R /Pg 3 0 R /K 0 >>"),
        ];
        for i in 1..=depth {
            let parent = if i == depth { end } else { 7 + i };
            objects.push(d(&format!("<< /Type /StructElem /S /P /P {parent} 0 R /K {} 0 R >>", 5 + i)));
        }
        let input = dir.write("in.pdf", &pdf(&objects, ""));
        let mut ws = open(&input, None);
        let drafts = ws.apply_draft(DraftOp::Add(vec![(0, r(70., 130., 60., 20.), Fill::White)])).unwrap().drafts;
        assert_eq!(ws.erase().unwrap_err(), CoreError::RedactUnsupportedContent(0), "{tag}");
        assert_eq!(ws.drafts(), drafts);
        assert_eq!(ws.info().redacted, 0);
    }
}

#[test]
fn actualtext_and_alt_removed_from_singular_form_structure_parent() {
    let dir = Dir::new("actual-form-structparent");
    let input = dir.write("in.pdf", &pdf(&[
        d("<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 7 0 R >>"),
        d("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
        d("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R /Resources << /XObject << /F 5 0 R /Other 6 0 R >> >> >>"),
        s("", b"/F Do /Other Do"),
        s(&format!("/Type /XObject /Subtype /Form /BBox [0 0 595 842] /StructParent 5 /Resources << {TEXT_FONT_RES} >>"), b"BT /F1 14 Tf 72 700 Td (Gizli) Tj ET"),
        s(&format!("/Type /XObject /Subtype /Form /BBox [0 0 595 842] /StructParent 6 /Resources << {TEXT_FONT_RES} >>"), b"BT /F1 14 Tf 72 650 Td (Public) Tj ET"),
        d("<< /Type /StructTreeRoot /K [8 0 R 9 0 R] /ParentTree << /Nums [5 8 0 R 6 9 0 R] >> >>"),
        d("<< /Type /StructElem /S /Figure /P 7 0 R /Pg 3 0 R /K << /Type /OBJR /Obj 5 0 R >> /ActualText (Form actual) /Alt (Form alternate) >>"),
        d("<< /Type /StructElem /S /Figure /P 7 0 R /Pg 3 0 R /K << /Type /OBJR /Obj 6 0 R >> /Alt (Other form alternate) >>"),
    ], ""));
    assert_tagged_text_absent_after_erase(
        &dir, &input, r(70., 130., 60., 20.), &["Gizli", "Form actual", "Form alternate"], &["Other form alternate"],
    );
}

fn assert_unreachable_text_refused(tag: &str, y: f32) {
    let dir = Dir::new(tag);
    let input = dir.copy("redact_unreachable.pdf", "in.pdf");
    let mut ws = open(&input, None);
    ws.apply_draft(DraftOp::Add(vec![(0, r(76., y, 101., 20.), Fill::White)])).unwrap();
    let before = (ws.list.clone(), ws.drafts(), ws.applied.to_vec(), ws.sources.len(), ws.history.can_undo(), ws.history.can_redo());
    let original = std::fs::read(&input).unwrap();
    assert_eq!(
        ws.erase().unwrap_err(),
        CoreError::RedactRefused { draft: before.1[0].id, reason: crate::RedactRefusal::UnreachableText },
    );
    assert_eq!((ws.list.clone(), ws.drafts(), ws.applied.to_vec(), ws.sources.len(), ws.history.can_undo(), ws.history.can_redo()), before);
    assert_eq!(std::fs::read(input).unwrap(), original);
}

#[test]
fn unreachable_pattern_text_refuses_erase() {
    assert_unreachable_text_refused("unreachable-pattern", 124.);
}

#[test]
fn unreachable_softmask_text_refuses_erase() {
    assert_unreachable_text_refused("unreachable-softmask", 224.);
}

#[test]
fn actualtext_verification_rejects_reintroduced_structure_keys() {
    let (_dir, stripped) = save_tagged_redaction("actual-verify", r(72., 131., 8., 15.));
    let reintroduced = open_pdf(&fixture("redact_actualtext.pdf"), None);
    assert_eq!(
        crate::redact_verify::check_accessibility(&stripped, 0, &reintroduced, 0, false),
        Err(CoreError::RedactVerifyFailed),
    );
}

fn assert_unreachable_type3_text_refuses_only_in_its_area(mode: u8) {
    let dir = Dir::new(&format!("unreachable-type3-{mode}"));
    let input = dir.write("in.pdf", &pdf(&[
        d("<< /Type /Catalog /Pages 2 0 R >>"),
        d("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
        d("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R /Resources << /Font << /T3 5 0 R /F1 7 0 R >> >> >>"),
        s("", format!("BT /T3 20 Tf {mode} Tr 72 700 Td (a) Tj 0 Tr /F1 14 Tf 130 0 Td (Duz metin) Tj ET").as_bytes()),
        d("<< /Type /Font /Subtype /Type3 /FontBBox [0 0 10 10] /FontMatrix [0.1 0 0 0.1 0 0] /CharProcs << /a 6 0 R >> /Encoding << /Differences [97 /a] >> /FirstChar 97 /LastChar 97 /Widths [10] /Resources << /Font << /F1 7 0 R >> >> >>"),
        s("", b"10 0 d0 BT /F1 4 Tf 1 0 Td (Ada) Tj ET"),
        d("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"),
    ], ""));
    let doc = open_pdf(&input, None);
    assert_eq!(crate::redact_graph::unreachable_text_in(&doc, 0, 0, &[r(201., 131., 70., 15.)]).unwrap(), None);
    let mut ws = open(&input, None);
    let drafts = ws.apply_draft(DraftOp::Add(vec![(0, r(72., 134., 18., 10.), Fill::White)])).unwrap().drafts;
    assert_eq!(
        ws.erase().unwrap_err(),
        CoreError::RedactRefused { draft: drafts[0].id, reason: crate::RedactRefusal::UnreachableText },
    );
    assert_eq!(ws.info().redacted, 0);
    let mut disjoint = open(&input, None);
    disjoint.apply_draft(DraftOp::Add(vec![(0, r(201., 130., 75., 20.), Fill::White)])).unwrap();
    disjoint.erase().unwrap();
    let disjoint_copy = dir.path("disjoint.pdf");
    disjoint.write_recovery(&disjoint_copy).unwrap();
    assert!(leaks(&disjoint_copy, None, "Duz metin", None).is_empty());
}

#[test]
fn unreachable_type3_text_refuses_only_in_its_area() {
    assert_unreachable_type3_text_refuses_only_in_its_area(0);
}

#[test]
fn unreachable_invisible_type3_text_refuses_only_in_its_area() {
    for mode in [3, 7] {
        assert_unreachable_type3_text_refuses_only_in_its_area(mode);
    }
}

// ---------------------------------------------------------------- Task 3 düzeltme turu 1

const TEXT_FONT_RES: &str = "/Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >>";

/// Tek sayfalı, verilen içerik ve kaynaklı PDF'te `Gizli` metnini siler ve kaydeder (doğrulama dahil).
fn erase_and_save_secret(tag: &str, content: &[u8], resources: &str) {
    let dir = Dir::new(tag);
    let input = dir.write("in.pdf", &pdf(&[
        d("<< /Type /Catalog /Pages 2 0 R >>"),
        d("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
        d(&format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R /Resources << {resources} >> >>")),
        s("", content),
    ], ""));
    let mut ws = open(&input, None);
    ws.apply_draft(DraftOp::Add(vec![(0, r(70., 130., 120., 20.), Fill::White)])).unwrap();
    ws.erase().unwrap();
    let out = dir.path("out.pdf");
    assert!(save_as(&mut ws, &out, false).unwrap().redaction_verified);
    assert!(open_pdf(&out, None).load_page(0).unwrap().search("Gizli", 1).unwrap().is_empty());
}

#[test]
fn erase_with_dangling_xobject_reference_still_works() {
    erase_and_save_secret("dangling-do", b"BT /F1 14 Tf 72 700 Td (Gizli) Tj ET /Fm9 Do", TEXT_FONT_RES);
}

#[test]
fn erase_with_missing_extgstate_name_still_works() {
    erase_and_save_secret("missing-gs", b"/Eksik gs BT /F1 14 Tf 72 700 Td (Gizli) Tj ET", TEXT_FONT_RES);
}

#[test]
fn erase_and_save_with_unresolved_oc_name_works() {
    erase_and_save_secret("unresolved-oc", b"/OC /oc1 BDC BT /F1 14 Tf 72 700 Td (Gizli) Tj ET EMC", TEXT_FONT_RES);
}

#[test]
fn shared_resources_do_not_keep_erased_span_properties() {
    let dir = Dir::new("shared-properties");
    let input = dir.write("in.pdf", &pdf(&[
        d("<< /Type /Catalog /Pages 2 0 R >>"),
        d("<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>"),
        d("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 5 0 R /Resources 7 0 R >>"),
        d("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 6 0 R /Resources 7 0 R >>"),
        s("", b"/Span /P1 BDC BT /F1 14 Tf 72 700 Td (Gizli) Tj ET EMC"),
        s("", b"BT /F1 14 Tf 72 700 Td (Baska sayfa) Tj ET"),
        d(&format!("<< {TEXT_FONT_RES} /Properties << /P1 << /ActualText (Gizli ozel) /Alt (Gizli ozel) >> >> >>")),
    ], ""));
    let mut ws = open(&input, None);
    ws.apply_draft(DraftOp::Add(vec![(0, r(70., 130., 120., 20.), Fill::White)])).unwrap();
    ws.erase().unwrap();
    let out = dir.path("out.pdf");
    assert!(save_as(&mut ws, &out, false).unwrap().redaction_verified);
    let bytes = std::fs::read(&out).unwrap();
    for (name, form) in forms("Gizli") {
        assert!(!has(&bytes, &form), "erased span text kept in the file ({name})");
    }
    assert!(!open_pdf(&out, None).load_page(1).unwrap().search("Baska", 1).unwrap().is_empty());
}

#[test]
fn verification_checks_touched_spans_in_the_reopened_file() {
    // Silinen parçanın yapı öğesine dokunuldu; anahtarlı özgün dosya hem "bellekteki kopya" hem "çıktı" olsa bile yakalanır.
    let dir = Dir::new("touched-struct");
    let input = dir.copy("redact_actualtext.pdf", "in.pdf");
    let mut ws = open(&input, None);
    ws.apply_draft(DraftOp::Add(vec![(0, r(72., 131., 8., 15.), Fill::White)])).unwrap();
    ws.erase().unwrap();
    let touched = ws.applied[0].touched.clone();
    assert!(touched.chunks_exact(3).any(|t| t[0] == 1), "a structure element was touched: {touched:?}");
    let original = open_pdf(&fixture("redact_actualtext.pdf"), None);
    assert_eq!(crate::redact_verify::check_accessibility(&original, 0, &original, 0, false), Ok(()), "the memory comparison cannot see it");
    assert_eq!(crate::redact_verify::check_touched_spans(&original, 0, &original, 0, &touched), Err(CoreError::RedactVerifyFailed));
    let out = dir.path("out.pdf");
    assert!(save_as(&mut ws, &out, false).unwrap().redaction_verified);
    let saved = open_pdf(&out, None);
    assert_eq!(crate::redact_verify::check_touched_spans(&original, 0, &saved, 0, &touched), Ok(()));
}

#[test]
fn verification_catches_keys_reintroduced_into_a_touched_inline_span() {
    let dir = Dir::new("touched-inline");
    let input = dir.copy("redact_actualtext.pdf", "in.pdf");
    let mut ws = open(&input, None);
    ws.apply_draft(DraftOp::Add(vec![(0, r(72., 211., 8., 15.), Fill::White)])).unwrap();
    ws.erase().unwrap();
    let touched = ws.applied[0].touched.clone();
    assert!(touched.chunks_exact(3).any(|t| t[0] == 0), "a property span was touched: {touched:?}");
    let out = dir.path("out.pdf");
    assert!(save_as(&mut ws, &out, false).unwrap().redaction_verified);
    let saved = open_pdf(&out, None);
    assert_eq!(crate::redact_verify::check_touched_spans(&saved, 0, &saved, 0, &touched), Ok(()));
    // Çıktıdaki kopya sözlüğe anahtar geri konur (doğrudan nesne düzenlemesi).
    let properties = saved.find_page(0).unwrap().get_dict_inheritable("Resources").unwrap().unwrap().get_dict("Properties").unwrap().unwrap();
    let mut changed = 0;
    for i in 0..properties.dict_len().unwrap() as i32 {
        let key = properties.get_dict_key(i).unwrap().unwrap().as_name().unwrap();
        if key.starts_with(b"YadatasSpan") {
            let value = properties.get_dict_val(i).unwrap().unwrap();
            let mut dict = value.resolve().unwrap().unwrap_or(value);
            let value = saved.new_string("Gizli").unwrap();
            dict.dict_put("ActualText", value).unwrap();
            changed += 1;
        }
    }
    assert!(changed > 0);
    assert_eq!(crate::redact_verify::check_touched_spans(&saved, 0, &saved, 0, &touched), Err(CoreError::RedactVerifyFailed));
}

#[test]
fn unreachable_refusal_names_the_first_touched_draft() {
    let dir = Dir::new("unreachable-first");
    let input = dir.copy("redact_unreachable.pdf", "in.pdf");
    let mut ws = open(&input, None);
    // Sıra: desen metnine değen (sondaki harf), değmeyen, ilk harfe değen. İlk değen taslak 0'dır (içerik sırasındaki ilk harf değil).
    let drafts = ws.apply_draft(DraftOp::Add(vec![
        (0, r(104., 128., 6., 14.), Fill::White),
        (0, r(400., 10., 10., 10.), Fill::White),
        (0, r(77., 128., 10., 14.), Fill::White),
    ])).unwrap().drafts;
    assert_eq!(ws.erase().unwrap_err(), CoreError::RedactRefused { draft: drafts[0].id, reason: crate::RedactRefusal::UnreachableText });
}

/// Zamanlama: metinsiz ince tarama deseni ve 1000 taslak. `cargo test -p pdf-core -j 2 -- --ignored hatch --nocapture`.
#[test]
#[ignore]
fn hatch_pattern_with_1000_drafts_probe_timing() {
    let dir = Dir::new("hatch-timing");
    let input = dir.write("in.pdf", &pdf(&[
        d("<< /Type /Catalog /Pages 2 0 R >>"),
        d("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
        d(&format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R /Resources << {TEXT_FONT_RES} /Pattern << /H 5 0 R >> >> >>")),
        s("", b"/Pattern cs /H scn 0 0 595 842 re f BT /F1 14 Tf 72 700 Td (Metin) Tj ET"),
        s("/Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 2 2] /XStep 2 /YStep 2 /Resources << >>", b"0 0 m 2 2 l S"),
    ], ""));
    let doc = open_pdf(&input, None);
    let rects: Vec<RectPt> = (0..1000).map(|i| r(10. + (i % 25) as f32 * 22., 10. + (i / 25) as f32 * 20., 10., 10.)).collect();
    let start = std::time::Instant::now();
    assert_eq!(crate::redact_graph::unreachable_text_in(&doc, 0, 0, &rects).unwrap(), None);
    eprintln!("probe of 1000 drafts on a text-free hatch page: {:?}", start.elapsed());
}

// ---------------------------------------------------------------- Task 3 düzeltme turu 2

fn assert_pattern_page_refused(tag: &str, content: &[u8], patterns: &[(&str, &[u8])], rect: RectPt) {
    let dir = Dir::new(tag);
    let mut objs = vec![
        d("<< /Type /Catalog /Pages 2 0 R >>"),
        d("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
        d(&format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R /Resources << {TEXT_FONT_RES} /Pattern << {} >> >> >>",
            (0..patterns.len()).map(|i| format!("/P{} {} 0 R", i + 1, i + 5)).collect::<Vec<_>>().join(" ")
        )),
        s("", content),
    ];
    for (extra, data) in patterns {
        objs.push(s(
            &format!("/Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 120 40] /XStep 120 /YStep 40 /Matrix [1 0 0 1 72 685] /Resources << {TEXT_FONT_RES} >> {extra}"),
            data,
        ));
    }
    let input = dir.write("in.pdf", &pdf(&objs, ""));
    let mut ws = open(&input, None);
    let drafts = ws.apply_draft(DraftOp::Add(vec![(0, rect, Fill::White)])).unwrap().drafts;
    assert_eq!(ws.erase().unwrap_err(), CoreError::RedactRefused { draft: drafts[0].id, reason: crate::RedactRefusal::UnreachableText });
}

#[test]
fn pattern_tile_with_text_operator_but_no_bt_refuses() {
    // Tj BT olmadan da çalışır ve döşeme yazı tipini üst grafik durumundan alır.
    assert_pattern_page_refused(
        "pattern-tj-no-bt",
        b"BT ET /Pattern cs /P1 scn 72 685 120 40 re f",
        &[("", b"/F1 20 Tf (Ada) Tj")],
        r(72., 140., 60., 20.),
    );
}

#[test]
fn pattern_tile_painting_with_the_other_pattern_refuses() {
    // P1 döşemesindeki çizgi, sıfırlanmayan öteki (çizgi) boyası olan P2 ile boyanır; P2 metin içerir.
    assert_pattern_page_refused(
        "pattern-other-side",
        b"/Pattern CS /P2 SCN /Pattern cs /P1 scn 72 685 120 40 re f",
        &[("", b"0 0 m 120 40 l S"), ("", b"BT /F1 20 Tf 5 15 Td (Ada) Tj ET")],
        r(76., 124., 101., 20.),
    );
}

fn mark_textonly(ws: &mut Workspace, needle: &str, page: u32) {
    let hits = ws.search(needle, page, page + 1, usize::MAX).unwrap();
    assert!(!hits.is_empty());
    let areas = hits.into_iter().flat_map(|hit| hit.rects).map(|area| (page, area, Fill::TextOnly)).collect();
    ws.apply_draft(DraftOp::Add(areas)).unwrap();
}

#[test]
fn textonly_removes_text_keeps_art() {
    let dir = Dir::new("textonly-art");
    let out = dir.path("out.pdf");
    let mut ws = open(&fixture("redact_textonly_art.pdf"), None);
    let reference = open(&fixture("redact_textonly_art_ref.pdf"), None);
    let render = |ws: &Workspace| {
        let (list, ctm, _) = ws.display_list(ws.page_ref(0).unwrap(), 2., false).unwrap();
        let pix = list.to_pixmap(&ctm, &mupdf::Colorspace::device_rgb(), false).unwrap();
        (pix.width(), pix.height(), pix.samples().to_vec())
    };
    assert!(render(&ws) != render(&reference));
    mark_textonly(&mut ws, "Yalniz metin silinecek", 0);
    mark_textonly(&mut ws, "Ikinci satir", 0);
    ws.erase().unwrap();
    assert!(save_as(&mut ws, &out, false).unwrap().redaction_verified);
    let saved = open(&out, None);
    assert!(saved.page_text(0).unwrap().is_empty());
    assert!(render(&saved) == render(&reference), "expected zero differing pixels");
}

#[test]
fn textonly_and_white_on_same_page() {
    let dir = Dir::new("textonly-mixed");
    let out = dir.path("out.pdf");
    let mut ws = open(&fixture("redact_textonly_art.pdf"), None);
    mark_textonly(&mut ws, "Yalniz metin silinecek", 0);
    let white = r(65., 305., 150., 35.);
    ws.apply_draft(DraftOp::Add(vec![(0, white, Fill::White)])).unwrap();
    ws.erase().unwrap();
    assert!(save_as(&mut ws, &out, false).unwrap().redaction_verified);
    let saved = open(&out, None);
    let shot = render_page(&saved);
    assert!(saved.page_text(0).unwrap().is_empty());
    assert_eq!(pixel_range(&shot, white), (255, 255));
    assert_eq!(pixel_range(&shot, r(95., 160., 130., 37.)), pixel_range(&render_page(&open(&fixture("redact_textonly_art_ref.pdf"), None)), r(95., 160., 130., 37.)));
}

#[test]
fn textonly_rotated_page() {
    let dir = Dir::new("textonly-rotated");
    let out = dir.path("out.pdf");
    let mut ws = open(&fixture("edit_rotated.pdf"), None);
    mark_textonly(&mut ws, "Duz satir 90", 0);
    ws.erase().unwrap();
    assert!(save_as(&mut ws, &out, false).unwrap().redaction_verified);
    let saved = open(&out, None);
    assert!(saved.page_text(0).unwrap().is_empty());
    assert!(!saved.page_text(1).unwrap().is_empty());
}

#[test]
fn textonly_encrypted_keeps_password() {
    let dir = Dir::new("textonly-encrypted");
    let out = dir.path("out.pdf");
    let mut ws = open(&fixture("redact_encrypted.pdf"), Some("test123"));
    mark_textonly(&mut ws, "28491057310", 0);
    ws.erase().unwrap();
    assert!(save_as(&mut ws, &out, false).unwrap().redaction_verified);
    let mut saved = PdfDocument::open(out.to_str().unwrap()).unwrap();
    assert!(saved.needs_password().unwrap());
    assert!(!saved.authenticate("yanlis").unwrap());
    assert!(saved.authenticate("test123").unwrap());
    assert!(leaks(&out, Some("test123"), "28491057310", None).is_empty());
}

#[test]
fn textonly_removes_all_touching_annots() {
    use mupdf::pdf::PdfAnnotationType as T;
    let dir = Dir::new("textonly-annots");
    let input = dir.path("in.pdf");
    let doc = open_pdf(&fixture("edit_link.pdf"), None);
    let mut page = doc.load_pdf_page(0).unwrap();
    for kind in [T::Text, T::Stamp] {
        let mut annot = page.create_annotation(kind).unwrap();
        annot.set_rect(mupdf::Rect::new(100., 85., 145., 109.)).unwrap();
    }
    assert_eq!(page.annotations().count(), 3);
    assert_eq!(page.widgets().count(), 1);
    doc.save(input.to_str().unwrap()).unwrap();
    let mut ws = open(&input, None);
    assert_eq!(ws.links(0).unwrap().len(), 1);
    ws.apply_draft(DraftOp::Add(vec![(0, r(65., 78., 235., 45.), Fill::TextOnly)])).unwrap();
    ws.erase().unwrap();
    let out = dir.path("out.pdf");
    assert!(save_as(&mut ws, &out, false).unwrap().redaction_verified);
    let saved = open_pdf(&out, None);
    let page = saved.load_pdf_page(0).unwrap();
    assert_eq!((page.annotations().count(), page.widgets().count()), (0, 0));
    assert!(open(&out, None).links(0).unwrap().is_empty());
}

#[test]
fn textonly_box_over_freetext_only_is_not_empty() {
    let dir = Dir::new("textonly-freetext");
    let out = dir.path("out.pdf");
    let mut ws = open(&fixture("edit_link.pdf"), None);
    ws.apply_draft(DraftOp::Add(vec![(0, r(254., 103., 20., 10.), Fill::TextOnly)])).unwrap();
    ws.erase().unwrap();
    assert!(save_as(&mut ws, &out, false).unwrap().redaction_verified);
    let saved = open_pdf(&out, None);
    assert_eq!(saved.load_pdf_page(0).unwrap().annotations().count(), 0);
    assert_eq!(saved.load_pdf_page(0).unwrap().widgets().count(), 1);
}

#[test]
fn textonly_box_over_widget_value_only_is_not_empty() {
    let dir = Dir::new("textonly-widget");
    let out = dir.path("out.pdf");
    let mut ws = open(&fixture("edit_link.pdf"), None);
    ws.apply_draft(DraftOp::Add(vec![(0, r(218., 87., 15., 7.), Fill::TextOnly)])).unwrap();
    ws.erase().unwrap();
    assert!(save_as(&mut ws, &out, false).unwrap().redaction_verified);
    let saved = open_pdf(&out, None);
    let page = saved.load_pdf_page(0).unwrap();
    assert_eq!((page.widgets().count(), page.annotations().count()), (0, 1));
}

#[test]
fn textonly_records_glyph_touched_outside_its_center() {
    let dir = Dir::new("textonly-edge");
    let input = dir.write("in.pdf", &ctl(b"BT /F1 20 Tf 72 700 Td (A) Tj ET", "", None));
    let mut ws = open(&input, None);
    ws.apply_draft(DraftOp::Add(vec![(0, r(74., 130., 2., 10.), Fill::TextOnly)])).unwrap();
    ws.erase().unwrap();
    assert_eq!(ws.applied[0].removed, ["A"]);
    let out = dir.path("out.pdf");
    assert!(save_as(&mut ws, &out, false).unwrap().redaction_verified);
    assert!(open(&out, None).page_text(0).unwrap().is_empty());
}

fn insert_textonly_glyph(doc: &mut PdfDocument, index: i32, glyph: char) {
    let mut page = doc.load_pdf_page(index).unwrap();
    let (font, _, _) = page.insert_font(doc, &mupdf::pdf::InsertFontOptions::new("Helvetica")).unwrap();
    let content = format!("q BT /{font} 20 Tf 72 700 Td ({glyph}) Tj ET Q\n");
    page.insert_contents(doc, content.as_bytes(), true).unwrap();
}

#[test]
fn textonly_erase_rejects_letter_left_in_area() {
    let dir = Dir::new("textonly-erase-letter");
    let bytes = ctl(b"BT /F1 20 Tf 72 700 Td (A) Tj ET", "", None);
    let input = dir.write("in.pdf", &bytes);
    let mut ws = open(&input, None);
    ws.apply_draft(DraftOp::Add(vec![(0, r(74., 130., 2., 10.), Fill::TextOnly)])).unwrap();
    let (list, drafts, page) = (ws.list.clone(), ws.drafts(), ws.page_text(0).unwrap());
    let steps = ws.history.steps().count();
    let hooks = Hooks { after_redact: Some(|doc, i| insert_textonly_glyph(doc, i, 'A')), ..Default::default() };
    assert_eq!(ws.erase_with(&hooks).unwrap_err(), CoreError::RedactFailed(0));
    assert_eq!(ws.list, list);
    assert_eq!(ws.drafts(), drafts);
    assert_eq!(ws.page_text(0).unwrap(), page);
    assert_eq!(ws.history.steps().count(), steps);
    assert_eq!(ws.sources.len(), 1);
    assert!(ws.applied.is_empty());
    assert_eq!(std::fs::read(&input).unwrap(), bytes);
    ws.erase().unwrap();
    assert!(ws.page_text(0).unwrap().is_empty());
}

#[test]
fn textonly_save_rejects_letter_left_in_area() {
    let dir = Dir::new("textonly-save-letter");
    let bytes = ctl(b"BT /F1 20 Tf 72 700 Td (A) Tj ET", "", None);
    let input = dir.write("in.pdf", &bytes);
    let mut ws = open(&input, None);
    ws.apply_draft(DraftOp::Add(vec![(0, r(74., 130., 2., 10.), Fill::TextOnly)])).unwrap();
    ws.erase().unwrap();
    assert_eq!(ws.applied[0].removed, ["A"]);
    // Silinen dizginin sayımı değişmesin, alandaki harfi yalnız konum denetimi yakalasın.
    let hooks = Hooks {
        before_redact_verify: Some(|path| {
            let mut doc = PdfDocument::from_bytes(&std::fs::read(path).unwrap()).unwrap();
            insert_textonly_glyph(&mut doc, 0, 'B');
            doc.save_with_options(path.to_str().unwrap(), final_options(false, true)).unwrap();
        }),
        ..Default::default()
    };
    assert_eq!(ws.save(SaveTarget::Overwrite, BACKUP_LIMIT_BYTES, &hooks, false, Default::default()).unwrap_err(), CoreError::RedactVerifyFailed);
    assert_eq!(std::fs::read(&input).unwrap(), bytes);
    assert!(ws.save(SaveTarget::Overwrite, BACKUP_LIMIT_BYTES, &Hooks::default(), false, Default::default()).unwrap().redaction_verified);
}

#[test]
fn textonly_ocr_layer_is_refused() {
    let mut ws = open(&fixture("edit_ocr.pdf"), None);
    let before = render_page(&ws);
    mark_textonly(&mut ws, "Taranmis satir", 0);
    let drafts = ws.drafts();
    assert_eq!(ws.erase().unwrap_err(), CoreError::RedactRefused { draft: drafts[0].id, reason: crate::RedactRefusal::ImageText });
    assert_eq!(ws.drafts(), drafts);
    assert_eq!(ws.redacted_counts(), (0, 0));
    assert!(!ws.page_text(0).unwrap().is_empty());
    assert!(render_page(&ws) == before);
}

#[test]
fn textonly_foreign_file_with_our_layer_tag_is_still_refused() {
    // Yalnız YadatasOcr etiketi yetmez, yazı tipi de bizim kaynağımız olmalı.
    let dir = Dir::new("textonly-foreign-tag");
    let input = dir.write("in.pdf", &ctl(
        b"q 400 0 0 600 20 50 cm BI /W 1 /H 1 /BPC 8 /CS /G ID \x00 EI Q /Layer <</Title (YadatasOcr)>> BDC BT 3 Tr /F1 12 Tf 72 100 Td (Yabanci satir) Tj ET EMC",
        "",
        None,
    ));
    let mut ws = open(&input, None);
    mark_textonly(&mut ws, "Yabanci", 0);
    let drafts = ws.drafts();
    assert_eq!(ws.erase().unwrap_err(), CoreError::RedactRefused { draft: drafts[0].id, reason: crate::RedactRefusal::ImageText });
}

#[test]
fn textonly_ocr_refusal_preserves_other_drafts_and_allows_cover() {
    let mut ws = open(&fixture("edit_ocr.pdf"), None);
    let cover = ws.apply_draft(DraftOp::Add(vec![(0, r(5., 5., 10., 10.), Fill::Black)])).unwrap().drafts[0].id;
    mark_textonly(&mut ws, "Taranmis satir", 0);
    let drafts = ws.drafts();
    let ocr = drafts.iter().find(|d| d.id != cover).unwrap().id;
    assert_eq!(ws.erase().unwrap_err(), CoreError::RedactRefused { draft: ocr, reason: crate::RedactRefusal::ImageText });
    assert_eq!(ws.drafts(), drafts);
    assert_eq!(ws.redacted_counts(), (0, 0));
    ws.apply_draft(DraftOp::UpdateFill(Fill::Black)).unwrap();
    assert_eq!(ws.erase().unwrap().info.redacted, 2);
}

#[test]
fn textonly_actualtext_image_not_text() {
    let dir = Dir::new("textonly-actualtext-image");
    let input = dir.write("in.pdf", &pdf(&[
        d("<< /Type /Catalog /Pages 2 0 R >>"),
        d("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
        d("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R >>"),
        s("", b"/Span << /ActualText (Yalanci metin) >> BDC q 60 0 0 60 72 700 cm BI /W 1 /H 1 /BPC 8 /CS /G ID \x00 EI Q EMC"),
    ], ""));
    let mut ws = open(&input, None);
    let drafts = ws.apply_draft(DraftOp::Add(vec![(0, r(65., 78., 75., 80.), Fill::TextOnly)])).unwrap().drafts;
    assert_eq!(ws.erase().unwrap_err(), CoreError::RedactRefused { draft: drafts[0].id, reason: crate::RedactRefusal::NoText });
}

#[test]
fn textonly_verify_catches_leak() {
    let dir = Dir::new("textonly-leak");
    let mut ws = open(&fixture("redact_textonly_art.pdf"), None);
    mark_textonly(&mut ws, "Yalniz metin silinecek", 0);
    ws.erase().unwrap();
    let out = dir.path("out.pdf");
    let hooks = Hooks { leak_redacted: true, ..Default::default() };
    assert_eq!(ws.save(SaveTarget::As(out.clone()), BACKUP_LIMIT_BYTES, &hooks, false, Default::default()).unwrap_err(), CoreError::RedactVerifyFailed);
    assert!(!out.exists());
}

// ---------------------------------------------------------------- MuPDF 1.28: süzgecin yeni harf konumlandırması

/// `word` sözcüğünün harflerini kaplayan dikdörtgen (komşu harflere ve satırlara değmesin diye kenarlardan içeri).
fn word_rect(chars: &[crate::text::TextChar], word: &str) -> RectPt {
    let text: String = chars.iter().map(|c| c.c).collect();
    let at = text[..text.find(word).unwrap()].chars().count();
    let (first, last) = (&chars[at].quad, &chars[at + word.chars().count() - 1].quad);
    r(first.ul.x + 1., first.ul.y + 5., last.ur.x - first.ul.x - 2., first.ll.y - first.ul.y - 10.)
}

/// `Veli` silinip kaydedilir: metin dosyada kalmaz, silinmeyen harfler yerinden oynamaz.
fn erase_veli_keeps_rest(tag: &str, content: &[u8]) {
    erase_word_keeps_rest(tag, &ctl(content, "", None), "Veli");
}

/// Aynısı, hazır dosya ve sözcükle. Tek harflik sözcük dosyanın baytlarında aranmaz (her yerde geçer).
fn erase_word_keeps_rest(tag: &str, bytes: &[u8], word: &str) {
    let dir = Dir::new(tag);
    let input = dir.write("in.pdf", bytes);
    let mut ws = open(&input, None);
    let before = flat(&ws.page_text(0).unwrap());
    let area = word_rect(&before, word);
    ws.apply_draft(DraftOp::Add(vec![(0, area, Fill::White)])).unwrap();
    ws.erase().unwrap();
    let after = flat(&ws.page_text(0).unwrap());
    assert!(!after.iter().map(|c| c.c).collect::<String>().contains(word));
    assert!(assert_kept(&before, &after, &[area]) > 0);
    let out = dir.path("out.pdf");
    assert!(save_as(&mut ws, &out, false).unwrap().redaction_verified);
    if word.chars().count() > 1 {
        assert!(leaks(&out, None, word, None).is_empty());
        assert!(!contains_anywhere(&open_pdf(&out, None), word));
    }
}

/// Gömülü yazı tipinde boşluk `.notdef`e gider: yazı tipindeki genişliği (750) `/W`den (278) farklıdır ve süzgeç komşu
/// boşluğu da kaldırabilir. Kaybolan boşluk ret nedeni değildir.
#[test]
fn erase_word_beside_notdef_space_succeeds() {
    let windows = PathBuf::from(std::env::var_os("WINDIR").unwrap());
    let arial = std::fs::read(windows.join("Fonts").join("arial.ttf")).unwrap();
    let font = mupdf::Font::from_bytes("Arial", &arial).unwrap();
    let gid = |c: u8| if c == b' ' { 0 } else { font.encode_character(c.into()).unwrap() };
    assert_eq!((font.advance_glyph(0).unwrap() * 1000.).round(), 750.);
    // CID = ASCII kodu.
    let map: Vec<u8> = (0..128u8).flat_map(|c| (gid(c) as u16).to_be_bytes()).collect();
    let widths: String = (32..127u8).map(|c| {
        let w = if c == b' ' { 278. } else { (font.advance_glyph(gid(c)).unwrap() * 1000.).round() };
        format!("{w} ")
    }).collect();
    let cmap = b"/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CMapName /T def /CMapType 2 def \
1 begincodespacerange <0000> <FFFF> endcodespacerange \
1 beginbfrange <0020> <007E> <0020> endbfrange \
endcmap CMapName currentdict /CMap defineresource pop end end";
    let text: String = "Ali Veli Can".bytes().map(|c| format!("{c:04X}")).collect();
    let bytes = pdf(
        &[
            d("<< /Type /Catalog /Pages 2 0 R >>"),
            d("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
            d(&format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] {FONT_RES} /Contents 4 0 R >>")),
            s("", format!("BT /F1 20 Tf 72 700 Td <{text}> Tj ET").as_bytes()),
            d("<< /Type /Font /Subtype /Type0 /BaseFont /ABCDEF+Arial /Encoding /Identity-H /DescendantFonts [6 0 R] /ToUnicode 7 0 R >>"),
            d(&format!("<< /Type /Font /Subtype /CIDFontType2 /BaseFont /ABCDEF+Arial /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /W [32 [{widths}]] /FontDescriptor 8 0 R /CIDToGIDMap 10 0 R >>")),
            s("", cmap),
            d("<< /Type /FontDescriptor /FontName /ABCDEF+Arial /Flags 32 /FontBBox [-665 -325 2000 1006] /ItalicAngle 0 /Ascent 905 /Descent -212 /CapHeight 716 /StemV 80 /FontFile2 9 0 R >>"),
            s("", &arial),
            s("", &map),
        ],
        "",
    );
    erase_word_keeps_rest("notdef-space", &bytes, "Veli");
}

#[test]
fn erase_middle_word_of_kerned_tj_array_keeps_rest() {
    erase_veli_keeps_rest("kerned-tj", b"BT /F1 20 Tf 72 700 Td [(Ali Ve) 30 (li ) -120 (Can)] TJ ET");
}

#[test]
fn erase_middle_word_with_word_spacing_keeps_rest() {
    erase_veli_keeps_rest("tw", b"BT /F1 20 Tf 7 Tw 72 700 Td [(Ali Veli Can)] TJ ET");
}

#[test]
fn erase_on_tstar_line_keeps_other_lines() {
    erase_veli_keeps_rest("tstar", b"BT /F1 20 Tf 40 TL 72 700 Td (Ali Bir) Tj T* [(Ali Veli Iki)] TJ T* (Can Uc) Tj ET");
}

/// Satır aralığı yalnız `TD` ile verilir, sonraki satırlar `'` ile yazılır.
#[test]
fn erase_on_quote_line_after_td_leading_keeps_other_lines() {
    erase_veli_keeps_rest("td-quote", b"BT /F1 20 Tf 72 700 Td (Ali) Tj 0 -40 TD (Bir) Tj (Veli Iki) ' (Can Uc) ' ET");
}

/// Aynısı `"` ile.
#[test]
fn erase_on_double_quote_line_after_td_leading_keeps_other_lines() {
    erase_veli_keeps_rest("td-dquote", b"BT /F1 20 Tf 72 700 Td (Ali) Tj 0 -40 TD (Bir) Tj 3 1 (Veli Iki) \" 3 1 (Can Uc) \" ET");
}

/// Yatay ölçek (`Tz`) 100 değilken `TJ` dizisinde kalan parçalar yerinde durmalı.
#[test]
fn erase_word_of_scaled_tj_array_keeps_rest() {
    erase_veli_keeps_rest("tz-tj", b"BT /F1 20 Tf 50 Tz 72 700 Td [(Ali ) -80 (Veli ) -120 (Can)] TJ ET");
}

/// Yalnız kırpma için yazılmış (Tr 7), `ET`'i eksik metin: silme ya kaldırmalı ya da reddetmeli.
#[test]
fn clip_only_text_without_et_is_removed_or_refused() {
    let dir = Dir::new("tr7-no-et");
    let input = dir.write("in.pdf", &ctl(b"BT /F1 20 Tf 7 Tr 72 700 Td (Gizli) Tj", "", None));
    let mut ws = open(&input, None);
    ws.apply_draft(DraftOp::Add(vec![(0, r(60., 120., 120., 30.), Fill::White)])).unwrap();
    if ws.erase().is_err() {
        return;
    }
    let out = dir.path("out.pdf");
    if save_as(&mut ws, &out, false).is_ok() {
        assert!(!contains_anywhere(&open_pdf(&out, None), "Gizli"));
    }
}

#[test]
fn erase_word_inside_one_tj_string_keeps_rest() {
    erase_veli_keeps_rest("one-tj", b"BT /F1 20 Tf 72 700 Td [(Ali Veli Can)] TJ ET");
}

#[test]
fn erase_word_inside_one_scaled_tj_string_keeps_rest() {
    erase_veli_keeps_rest("one-tz-tj", b"BT /F1 20 Tf 50 Tz 72 700 Td [(Ali Veli Can)] TJ ET");
}

/// Metin matrisinin determinantı çok küçük (0,0004): aralıklar yine korunmalı, süreç düşmemeli.
#[test]
fn erase_word_under_tiny_text_matrix_keeps_rest() {
    erase_veli_keeps_rest("tiny-tm", b"BT /F1 600 Tf 0.02 0 0 0.02 72 700 Tm [(Ali ) -80 (Veli ) -120 (Can)] TJ ET");
}

/// `Tj` ile tek silinen harf: sonraki `Tj` yerinde kalmalı.
#[test]
fn erase_single_letter_between_tj_keeps_rest() {
    erase_word_keeps_rest("one-letter", &ctl(b"BT /F1 20 Tf 72 700 Td (Ali V) Tj (Can) Tj ET", "", None), "V");
}

/// Tek sayfa ve `/Fm0` adlı tek Form; ikisi de aynı yazı tipini (nesne 5) adıyla bilir.
fn with_form(page: &[u8], bbox: &str, form: &[u8]) -> Vec<u8> {
    pdf(
        &[
            d("<< /Type /Catalog /Pages 2 0 R >>"),
            d("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
            d("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 5 0 R >> /XObject << /Fm0 6 0 R >> >> /Contents 4 0 R >>"),
            s("", page),
            d(HELV),
            s(&format!("/Type /XObject /Subtype /Form /BBox [{bbox}] {FONT_RES}"), form),
        ],
        "",
    )
}

/// Ya silme/kayıt reddedilir ya da `Veli` çıktıda hiçbir yerde yoktur (sayfa metni, açılmış akışlar, `codes` doluysa glif kodları).
fn refused_or_gone(tag: &str, bytes: &[u8], codes: &[u8]) {
    let dir = Dir::new(tag);
    let input = dir.write("in.pdf", bytes);
    let mut ws = open(&input, None);
    let before = flat(&ws.page_text(0).unwrap());
    // Harfler sayfa dışına dağılmışsa (büyük `Tc`) yalnız görünen `V` işaretlenir.
    let word = if before.iter().map(|c| c.c).collect::<String>().contains("Veli") { "Veli" } else { "V" };
    ws.apply_draft(DraftOp::Add(vec![(0, word_rect(&before, word), Fill::White)])).unwrap();
    let refused = |e: CoreError| assert!(matches!(e, CoreError::RedactFailed(_) | CoreError::RedactRefused { reason: crate::RedactRefusal::PartialLetter, .. } | CoreError::RedactUnsupportedContent(_) | CoreError::RedactVerifyFailed), "{tag}: {e:?}");
    if let Err(e) = ws.erase() {
        return refused(e);
    }
    let out = dir.path("out.pdf");
    if let Err(e) = save_as(&mut ws, &out, false) {
        assert!(!out.exists());
        return refused(e);
    }
    assert_eq!(leaks(&out, None, "Veli", None), Vec::<String>::new(), "{tag}");
    let doc = open_pdf(&out, None);
    assert!(!contains_anywhere(&doc, "Veli"), "{tag}");
    if !codes.is_empty() {
        let hex = hex_of(codes);
        for x in 1..doc.xref_len().unwrap() as i32 {
            let Ok(obj) = doc.new_indirect(x, 0) else { continue };
            if obj.is_stream().unwrap_or(false) {
                let data = obj.read_stream().unwrap_or_default();
                let text = String::from_utf8_lossy(&data).to_uppercase();
                assert!(!has(&data, codes) && !text.contains(&hex), "{tag}: glyph codes in stream {x}");
            }
        }
    }
}

#[test]
fn second_stray_q_is_removed_or_refused() {
    refused_or_gone("stray-q", &ctl(b"Q 1 0 0 1 0 500 cm Q BT /F1 20 Tf 72 200 Td (Veli) Tj ET", "", None), b"");
}

#[test]
fn restore_inside_text_object_after_empty_clip_is_removed_or_refused() {
    refused_or_gone("q-in-bt", &ctl(b"/F1 20 Tf BT 72 700 Td (Ali) Tj q 0 0 1 1 re W n 5 5 1 1 re W n 0 -40 Td Q (Veli) Tj ET", "", None), b"");
}

#[test]
fn text_object_opened_in_empty_clip_is_removed_or_refused() {
    refused_or_gone("bt-lost", &ctl(b"/F1 20 Tf q 0 0 1 1 re W n 5 5 1 1 re W n BT 72 700 Td Q (Veli) Tj ET", "", None), b"");
}

/// Aynısı Identity-H ile: glif kodları da denetlenir.
#[test]
fn text_object_opened_in_empty_clip_with_identity_h_is_removed_or_refused() {
    let cmap = b"/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CMapName /T def /CMapType 2 def \
1 begincodespacerange <0000> <FFFF> endcodespacerange \
4 beginbfchar <0001> <0056> <0002> <0065> <0003> <006C> <0004> <0069> endbfchar \
endcmap CMapName currentdict /CMap defineresource pop end end";
    let bytes = pdf(
        &[
            d("<< /Type /Catalog /Pages 2 0 R >>"),
            d("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
            d(&format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] {FONT_RES} /Contents 4 0 R >>")),
            s("", b"/F1 20 Tf q 0 0 1 1 re W n 5 5 1 1 re W n BT 72 700 Td Q <0001000200030004> Tj ET"),
            d("<< /Type /Font /Subtype /Type0 /BaseFont /Helvetica /Encoding /Identity-H /DescendantFonts [6 0 R] /ToUnicode 7 0 R >>"),
            d("<< /Type /Font /Subtype /CIDFontType2 /BaseFont /Helvetica /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /DW 600 /FontDescriptor 8 0 R >>"),
            s("", cmap),
            // Tanımlayıcı olmadan MuPDF yazı tipini yüklemez ve kodlar Unicode'a çevrilmez.
            d("<< /Type /FontDescriptor /FontName /Helvetica /Flags 32 /FontBBox [0 -200 1000 900] /ItalicAngle 0 /Ascent 800 /Descent -200 /CapHeight 700 /StemV 80 >>"),
        ],
        "",
    );
    refused_or_gone("bt-lost-cid", &bytes, &[0, 1, 0, 2, 0, 3, 0, 4]);
}

/// Form, çağıranın satır aralığını (`TL`) devralır.
#[test]
fn form_using_callers_leading_is_removed_or_refused() {
    refused_or_gone("form-tl", &with_form(b"100 TL /Fm0 Do", "0 650 595 720", b"BT /F1 20 Tf 72 780 Td T* (Veli) Tj ET"), b"");
}

/// Form, çağıranın harf aralığını (`Tc`) devralır.
#[test]
fn form_using_callers_char_spacing_is_removed_or_refused() {
    refused_or_gone("form-tc", &with_form(b"BT 300 Tc ET /Fm0 Do", "0 0 595 842", b"BT /F1 20 Tf 72 700 Td (AVeli) Tj ET"), b"");
}

/// Sayfa kendi `TD` satır aralığını yazdıktan sonra Form'da sıfır kaydırma `T*` olmamalı.
#[test]
fn erase_beside_form_with_zero_move_keeps_rest() {
    let bytes = with_form(
        b"BT /F1 20 Tf 72 700 Td (Ali) Tj 0 -40 Td (Veli) Tj ET 1 0 0 1 300 300 cm /Fm0 Do",
        "-10 -10 200 50",
        b"BT /F1 20 Tf (Can) Tj 0 0 Td (Can) Tj ET",
    );
    erase_word_keeps_rest("form-zero-td", &bytes, "Veli");
}

/// Metin nesnesi içinde `Do` desteklenmez: reddedilir.
#[test]
fn form_drawn_inside_text_object_is_refused() {
    for y in ["300", "5000"] {
        let dir = Dir::new(&format!("do-in-bt-{y}"));
        let page = format!("BT /F1 20 Tf 72 {y} Td /Fm0 Do (Veli) Tj ET");
        let input = dir.write("in.pdf", &with_form(page.as_bytes(), "0 0 595 842", b"BT 72 700 Td ET"));
        let mut ws = open(&input, None);
        let before = flat(&ws.page_text(0).unwrap());
        ws.apply_draft(DraftOp::Add(vec![(0, word_rect(&before, "Veli"), Fill::White)])).unwrap();
        // Ret süzgecin sayacından gelir.
        assert_eq!(ws.erase().unwrap_err(), CoreError::RedactUnsupportedContent(0), "{y}: {before:?}");
    }
}

/// Aynısı, harflerin Unicode'u boşluk (ToUnicode U+0020): görünen glif de harf sayılır.
#[test]
fn form_drawn_inside_text_object_with_space_unicode_is_refused() {
    let cmap = b"/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CMapName /T def /CMapType 2 def \
1 begincodespacerange <00> <FF> endcodespacerange \
4 beginbfchar <56> <0020> <65> <0020> <6C> <0020> <69> <0020> endbfchar \
endcmap CMapName currentdict /CMap defineresource pop end end";
    let bytes = pdf(
        &[
            d("<< /Type /Catalog /Pages 2 0 R >>"),
            d("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
            d("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 5 0 R >> /XObject << /Fm0 6 0 R >> >> /Contents 4 0 R >>"),
            s("", b"BT /F1 20 Tf 72 300 Td /Fm0 Do (Veli) Tj ET"),
            d("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /ToUnicode 7 0 R >>"),
            s(&format!("/Type /XObject /Subtype /Form /BBox [0 0 595 842] {FONT_RES}"), b"BT 72 700 Td ET"),
            s("", cmap),
        ],
        "",
    );
    let dir = Dir::new("do-in-bt-space");
    let input = dir.write("in.pdf", &bytes);
    let mut ws = open(&input, None);
    let before = flat(&ws.page_text(0).unwrap());
    let shown: Vec<_> = before.iter().collect();
    let (first, last) = (shown.first().unwrap().quad, shown.last().unwrap().quad);
    let area = r(first.ul.x + 1., first.ul.y + 5., last.ur.x - first.ul.x - 2., first.ll.y - first.ul.y - 10.);
    ws.apply_draft(DraftOp::Add(vec![(0, area, Fill::White)])).unwrap();
    assert!(matches!(ws.erase(), Err(CoreError::RedactFailed(0) | CoreError::RedactUnsupportedContent(0))), "{before:?}");
}

/// Akış `ET`siz, açık `q` ile biterse okuyucunun sonda ürettiği `Q` aykırılık sayılmaz.
#[test]
fn unclosed_stream_end_is_not_an_anomaly() {
    erase_veli_keeps_rest("open-q-end", b"q BT /F1 20 Tf 72 700 Td (Ali Veli Can) Tj");
}

#[test]
fn erase_word_before_tj_with_word_spacing_keeps_rest() {
    erase_veli_keeps_rest("tw-tj", b"BT /F1 20 Tf 7 Tw 72 700 Td (Ali Veli Can) Tj ET");
}

/// Olağan Form'lu belgede sil, kaydet, yeniden aç, yine sil.
#[test]
fn erase_again_after_reopen_on_a_form_document() {
    let dir = Dir::new("erase-twice-form");
    let mut input = fixture("redact_xobject.pdf");
    for (word, name) in [("Ortak", "one.pdf"), ("Metin", "two.pdf")] {
        let mut ws = open(&input, None);
        let before = flat(&ws.page_text(0).unwrap());
        ws.apply_draft(DraftOp::Add(vec![(0, word_rect(&before, word), Fill::White)])).unwrap();
        ws.erase().unwrap();
        let out = dir.path(name);
        assert!(save_as(&mut ws, &out, false).unwrap().redaction_verified);
        assert!(!flat(&open(&out, None).page_text(0).unwrap()).iter().map(|c| c.c).collect::<String>().contains(word));
        input = out;
    }
}

/// Kendini çizen Form: silme reddedilir; çökme ve sonsuz döngü olmaz.
#[test]
fn self_referencing_form_does_not_crash() {
    let bytes = pdf(
        &[
            d("<< /Type /Catalog /Pages 2 0 R >>"),
            d("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
            d("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 5 0 R >> /XObject << /Fm0 6 0 R >> >> /Contents 4 0 R >>"),
            s("", b"BT /F1 20 Tf 72 700 Td (Ali Veli) Tj ET /Fm0 Do"),
            d(HELV),
            s("/Type /XObject /Subtype /Form /BBox [0 0 595 842] /Resources << /XObject << /Fm0 6 0 R >> >>", b"/Fm0 Do"),
        ],
        "",
    );
    let dir = Dir::new("self-form");
    let input = dir.write("in.pdf", &bytes);
    let mut ws = open(&input, None);
    let before = flat(&ws.page_text(0).unwrap());
    ws.apply_draft(DraftOp::Add(vec![(0, word_rect(&before, "Veli"), Fill::White)])).unwrap();
    assert_eq!(ws.erase().unwrap_err(), CoreError::RedactFailed(0));
}

/// Olağan belgelerde süzgeç hiçbir aykırılık saymaz (yoksa her silme reddedilirdi).
#[test]
fn ordinary_documents_count_no_redaction_anomaly() {
    for name in ["report.pdf", "book_12.pdf", "mixed.pdf", "rotated.pdf", "forms.pdf", "annots.pdf", "redact_personal.pdf",
        "redact_xobject.pdf", "redact_scan_ocr.pdf", "redact_textonly_art.pdf", "edit_shared_xobject.pdf"]
    {
        let doc = open_pdf(&fixture(name), None);
        doc.take_redact_anomalies().unwrap();
        for i in 0..doc.page_count().unwrap() {
            let mut page = doc.load_pdf_page(i).unwrap();
            let annot = page.add_redact_annotation(mupdf::Rect::new(0., 0., 1., 1.)).unwrap();
            annot.apply_redaction_with_options(mupdf::pdf::PdfRedactOptions::default()).unwrap();
            assert_eq!(doc.take_redact_anomalies().unwrap(), 0, "{name} page {i}");
        }
    }
}

// ---------------------------------------------------------------- Eksi genişlik ve aynalı metin

/// Dört harfli Type 3 yazı tipiyle (her harf 50..550 × 0..700 dikdörtgen) tek sayfa. `a`: FontMatrix'in yatay ölçeği.
fn type3_pdf(content: &[u8], a: &str, width: i32) -> Vec<u8> {
    type3_glyph_pdf(content, a, width, "600 0 d0 50 0 500 700 re f")
}

fn type3_glyph_pdf(content: &[u8], a: &str, width: i32, glyph: &str) -> Vec<u8> {
    let widths = vec![width.to_string(); 23].join(" ");
    pdf(
        &[
            d("<< /Type /Catalog /Pages 2 0 R >>"),
            d("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
            d(&format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] {FONT_RES} /Contents 4 0 R >>")),
            s("", content),
            d(&format!("<< /Type /Font /Subtype /Type3 /FontBBox [0 0 600 700] /FontMatrix [{a} 0 0 0.001 0 0] /CharProcs 6 0 R \
                /Encoding << /Differences [86 /V 101 /e 105 /i 108 /l] >> /FirstChar 86 /LastChar 108 /Widths [{widths}] >>")),
            d("<< /V 7 0 R /e 7 0 R /i 7 0 R /l 7 0 R >>"),
            s("", glyph.as_bytes()),
        ],
        "",
    )
}

/// Tek sayfa; `/F1` = `font` (nesne 5), `extra` nesne 6'dan başlar.
fn font_pdf(content: &[u8], font: &str, extra: Vec<Obj>) -> Vec<u8> {
    let mut objects = vec![
        d("<< /Type /Catalog /Pages 2 0 R >>"),
        d("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
        d(&format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] {FONT_RES} /Contents 4 0 R >>")),
        s("", content),
        d(font),
    ];
    objects.extend(extra);
    pdf(&objects, "")
}

fn negative_type1(content: &[u8]) -> Vec<u8> {
    let widths = vec!["-500"; 95].join(" ");
    font_pdf(content, &format!("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /FirstChar 32 /LastChar 126 /Widths [{widths}] >>"), vec![])
}

/// Dikey yazı (Identity-V); kodlar Helvetica'nın `Veli` glif numaralarıdır. `w2`: dikey ilerleme.
fn vertical_pdf(w2: i32) -> Vec<u8> {
    let cmap = b"/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CMapName /T def /CMapType 2 def \
1 begincodespacerange <0000> <FFFF> endcodespacerange \
4 beginbfchar <0037> <0056> <0046> <0065> <004D> <006C> <004A> <0069> endbfchar \
endcmap CMapName currentdict /CMap defineresource pop end end";
    font_pdf(
        b"BT /F1 20 Tf 300 700 Td <00370046004D004A> Tj ET",
        "<< /Type /Font /Subtype /Type0 /BaseFont /Helvetica /Encoding /Identity-V /DescendantFonts [6 0 R] /ToUnicode 7 0 R >>",
        vec![
            d(&format!("<< /Type /Font /Subtype /CIDFontType2 /BaseFont /Helvetica /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /DW 600 /DW2 [880 {w2}] /FontDescriptor 8 0 R >>")),
            s("", cmap),
            d("<< /Type /FontDescriptor /FontName /Helvetica /Flags 32 /FontBBox [0 -200 1000 900] /ItalicAngle 0 /Ascent 800 /Descent -200 /CapHeight 700 /StemV 80 >>"),
        ],
    )
}

/// `mark` görünen ilk harfin mürekkebi üstündedir. Sonuç: "partial" (yalnız bir kısmı kapalı reddi), "refused" (desteklenmeyen içerik), "erased" ya da "kept".
fn mark_first_letter(tag: &str, bytes: &[u8], mark: RectPt) -> &'static str {
    let dir = Dir::new(tag);
    let input = dir.write("in.pdf", bytes);
    let mut ws = open(&input, None);
    assert!(pixel_range(&render_page(&ws), mark).0 < 128, "{tag}: no ink under the mark");
    ws.apply_draft(DraftOp::Add(vec![(0, mark, Fill::White)])).unwrap();
    let refused = |e: CoreError| {
        match e {
            CoreError::RedactRefused { reason: crate::RedactRefusal::PartialLetter, .. } => "partial",
            CoreError::RedactUnsupportedContent(0) => "refused",
            _ => panic!("{tag}: {e:?}"),
        }
    };
    if let Err(e) = ws.erase() {
        return refused(e);
    }
    let out = dir.path("out.pdf");
    match save_as(&mut ws, &out, false) {
        Err(e) => refused(e),
        Ok(outcome) => {
            assert!(outcome.redaction_verified, "{tag}");
            let text: String = flat(&open(&out, None).page_text(0).unwrap()).iter().map(|c| c.c).collect();
            if text.contains('V') || contains_anywhere(&open_pdf(&out, None), "Veli") { "kept" } else { "erased" }
        }
    }
}

fn check_outcomes(cases: Vec<(&str, Vec<u8>, RectPt, &str)>) {
    let got: Vec<_> = cases.iter().map(|(tag, bytes, mark, _)| (*tag, mark_first_letter(tag, bytes, *mark))).collect();
    println!("{got:?}");
    assert_eq!(got, cases.iter().map(|c| (c.0, c.3)).collect::<Vec<_>>());
}

const BT_VELI: &[u8] = b"BT /F1 20 Tf 72 700 Td (Veli) Tj ET";

/// Yazı tipinin ölçüleri alışılmadık olsa da işaretlenen mürekkebin harfi ya silinir ya da silme reddedilir.
#[test]
fn marked_ink_is_erased_or_refused() {
    let form = {
        let widths = vec!["-500"; 95].join(" ");
        pdf(
            &[
                d("<< /Type /Catalog /Pages 2 0 R >>"),
                d("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
                d("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /XObject << /Fm0 6 0 R >> >> /Contents 4 0 R >>"),
                s("", b"/Fm0 Do"),
                d(&format!("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /FirstChar 32 /LastChar 126 /Widths [{widths}] >>")),
                s(&format!("/Type /XObject /Subtype /Form /BBox [0 0 595 842] {FONT_RES}"), BT_VELI),
            ],
            "",
        )
    };
    let small_box = "0 0 0 0 10 10 d1 50 0 500 700 re f";
    check_outcomes(vec![
        ("neg-type1", negative_type1(BT_VELI), r(76., 130., 7., 10.), "partial"),
        ("neg-type1-form", form, r(76., 130., 7., 10.), "partial"),
        ("neg-type3", type3_pdf(BT_VELI, "0.001", -600), r(76., 130., 6., 10.), "partial"),
        ("mirror-matrix", type3_pdf(BT_VELI, "-0.001", 600), r(63., 130., 6., 10.), "erased"),
        ("mirror-matrix-neg-widths", type3_pdf(BT_VELI, "-0.001", -600), r(63., 130., 6., 10.), "partial"),
        ("zero-type3", type3_pdf(BT_VELI, "0.001", 0), r(74., 130., 7., 10.), "partial"),
        ("zero-declared-box", type3_glyph_pdf(BT_VELI, "0.001", 0, small_box), r(74., 130., 7., 10.), "partial"),
        ("vertical", vertical_pdf(-1000), r(295., 147., 10., 12.), "partial"),
        ("vertical-upward", vertical_pdf(1000), r(295., 147., 10., 12.), "erased"),
        // Mürekkebin yalnız bir yanını kaplayan alan.
        ("side-neg-type3", type3_pdf(BT_VELI, "0.001", -600), r(79., 130., 5., 10.), "partial"),
        ("side-zero-type3", type3_pdf(BT_VELI, "0.001", 0), r(79., 130., 5., 10.), "partial"),
    ]);
}

/// Taban `V`, üstüne binen sıfır genişlikli aksan `e` (mürekkebi başlangıcının solunda), ayrı bir `l`.
fn accent_pdf() -> Vec<u8> {
    pdf(
        &[
            d("<< /Type /Catalog /Pages 2 0 R >>"),
            d("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
            d(&format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] {FONT_RES} /Contents 4 0 R >>")),
            s("", b"BT /F1 20 Tf 72 700 Td (Ve) Tj 60 0 Td (l) Tj ET"),
            d("<< /Type /Font /Subtype /Type3 /FontBBox [-600 0 600 900] /FontMatrix [0.001 0 0 0.001 0 0] /CharProcs 6 0 R \
                /Encoding << /Differences [86 /V 101 /e 108 /l] >> /FirstChar 86 /LastChar 108 \
                /Widths [600 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 600] >>"),
            d("<< /V 7 0 R /e 8 0 R /l 7 0 R >>"),
            s("", b"600 0 d0 50 0 500 700 re f"),
            s("", b"0 0 d0 -400 750 200 150 re f"),
        ],
        "",
    )
}

#[test]
fn combining_accent_goes_with_its_letter_and_stays_beside_another_word() {
    // Harf kutusunu aksanın başlangıcına kadar kaplayan alan ikisini de siler; yandaki sözcüğün alanı ikisine de dokunmaz.
    for (tag, mark, kept) in [("accent-base", r(73., 125., 11.5, 16.), "l"), ("accent-neighbour", r(133., 125., 9., 16.), "Ve")] {
        let dir = Dir::new(tag);
        let mut ws = open(&dir.write("in.pdf", &accent_pdf()), None);
        ws.apply_draft(DraftOp::Add(vec![(0, mark, Fill::White)])).unwrap();
        ws.erase().unwrap();
        let out = dir.path("out.pdf");
        assert!(save_as(&mut ws, &out, false).unwrap().redaction_verified, "{tag}");
        let text: String = flat(&open(&out, None).page_text(0).unwrap()).iter().map(|c| c.c).filter(|c| !c.is_whitespace()).collect();
        assert_eq!(text, kept, "{tag}");
    }
    // Harfi kaplayıp aksanın başlangıcına ulaşmayan alan: aksan harfiyle birlikte gider.
    check_outcomes(vec![("accent-inside", accent_pdf(), r(73., 125., 9., 16.), "erased")]);
}

/// Mürekkebi birbirinden uzak parçalardan oluşan glif de işaretlenen yerde silinir ya da reddedilir.
#[test]
fn far_apart_ink_is_erased_or_refused() {
    check_outcomes(vec![
        ("far-zero-width", type3_glyph_pdf(BT_VELI, "0.001", 0, "0 0 d0 100 0 500 700 re f -20000 0 10 10 re f"), r(74., 130., 7., 10.), "partial"),
        ("far-both-sides", type3_glyph_pdf(BT_VELI, "0.001", 600, "600 0 d0 5000 0 500 700 re f -4400 0 10 10 re f"), r(174., 130., 7., 10.), "partial"),
    ]);
}

/// Glifi bir görüntü olan Type 3 yazı tipi.
#[test]
fn image_glyph_is_erased_or_refused() {
    let image = "0 0 d0 q 500 0 0 700 100 0 cm BI /W 1 /H 1 /CS /G /BPC 8 /F /AHx ID 00> EI Q";
    check_outcomes(vec![("image-glyph", type3_glyph_pdf(BT_VELI, "0.001", 0, image), r(74., 130., 7., 10.), "refused")]);
}

/// Gömülü Arial ile tek satır; aksanlar ayrık (U+0301, sıfır ilerleme).
fn arial_pdf(text: &str) -> Option<Vec<u8>> {
    arial_tj(&[(0, text)])
}

/// `parts`: (öncesindeki `TJ` sayısı, metin). Arial bu bilgisayarda yoksa `None`; test atlanır.
fn arial_tj(parts: &[(i32, &str)]) -> Option<Vec<u8>> {
    let windows = PathBuf::from(std::env::var_os("WINDIR")?);
    let Ok(arial) = std::fs::read(windows.join("Fonts").join("arial.ttf")) else {
        println!("skipped: arial.ttf not found");
        return None;
    };
    let text: String = parts.iter().map(|p| p.1).collect();
    let font = mupdf::Font::from_bytes("Arial", &arial).unwrap();
    let gid = |c: char| font.encode_character(c as i32).unwrap();
    let mut letters: Vec<char> = text.chars().collect();
    letters.sort_unstable();
    letters.dedup();
    let map: String = letters.iter().map(|&c| format!("<{:04X}> <{:04X}> ", gid(c), c as u32)).collect();
    let widths: String = letters.iter().map(|&c| {
        let w = if c == '\u{301}' { 0. } else { (font.advance_glyph(gid(c)).unwrap() * 1000.).round() };
        format!("{} [{w}] ", gid(c))
    }).collect();
    let codes: String = parts.iter().map(|(adj, part)| {
        format!("{adj} <{}> ", part.chars().map(|c| format!("{:04X}", gid(c))).collect::<String>())
    }).collect();
    let cmap = format!("/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CMapName /T def /CMapType 2 def \
1 begincodespacerange <0000> <FFFF> endcodespacerange \
{} beginbfchar {map}endbfchar \
endcmap CMapName currentdict /CMap defineresource pop end end", letters.len());
    Some(pdf(
        &[
            d("<< /Type /Catalog /Pages 2 0 R >>"),
            d("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
            d(&format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] {FONT_RES} /Contents 4 0 R >>")),
            s("", format!("BT /F1 20 Tf 72 700 Td [{codes}] TJ ET").as_bytes()),
            d("<< /Type /Font /Subtype /Type0 /BaseFont /ABCDEF+Arial /Encoding /Identity-H /DescendantFonts [6 0 R] /ToUnicode 7 0 R >>"),
            d(&format!("<< /Type /Font /Subtype /CIDFontType2 /BaseFont /ABCDEF+Arial /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /W [{widths}] /FontDescriptor 8 0 R /CIDToGIDMap /Identity >>")),
            s("", cmap.as_bytes()),
            d("<< /Type /FontDescriptor /FontName /ABCDEF+Arial /Flags 32 /FontBBox [-665 -325 2000 1006] /ItalicAngle 0 /Ascent 905 /Descent -212 /CapHeight 716 /StemV 80 /FontFile2 9 0 R >>"),
            s("", &arial),
        ],
        "",
    ))
}

/// `from..to` harflerinin seçim alanını (tam kutular; `inset` kadar içeriden) siler. Ok: kalan metin, boşluksuz.
fn erase_letters(tag: &str, input: &Path, from: usize, to: usize, inset: f32, fill: Fill, out: &str) -> Result<String, CoreError> {
    let dir = input.parent().unwrap();
    let mut ws = open(input, None);
    let before = flat(&ws.page_text(0).unwrap());
    let (first, last) = (before[from].quad, before[to - 1].quad);
    let area = r(first.ul.x + inset, first.ul.y, last.ur.x - first.ul.x - 2. * inset, first.ll.y - first.ul.y);
    ws.apply_draft(DraftOp::Add(vec![(0, area, fill)])).unwrap();
    ws.erase()?;
    let out = dir.join(out);
    assert!(save_as(&mut ws, &out, false)?.redaction_verified, "{tag}");
    Ok(flat(&open(&out, None).page_text(0).unwrap()).iter().map(|c| c.c).filter(|c| !c.is_whitespace()).collect())
}

#[test]
fn exact_marks_on_decomposed_text() {
    // Harf sırası: a e ´ [boşluk] l a
    let spaced = "ae\u{301} la";
    let joined = "ae\u{301}la";
    let mut got = Vec::new();
    for (tag, text, from, to, inset) in [
        ("word-after-accent", spaced, 4, 6, 0.),
        ("word-with-accent", spaced, 0, 3, 0.),
        ("cluster-mid-word", joined, 1, 3, 0.),
        ("base-only-mid-word", joined, 1, 2, 0.),
        ("base-inside", joined, 1, 2, 1.),
        ("letter-after-cluster", joined, 3, 4, 0.),
        ("letters-after-cluster", joined, 3, 5, 0.),
        ("letter-before-cluster", joined, 0, 1, 0.),
    ] {
        let dir = Dir::new(tag);
        let Some(bytes) = arial_pdf(text) else { return };
        let input = dir.write("in.pdf", &bytes);
        got.push((tag, erase_letters(tag, &input, from, to, inset, Fill::White, "out.pdf")));
    }
    println!("{got:#?}");
    let ok = |t: &str| Ok::<_, CoreError>(t.to_string());
    let want = [
        ok("ae\u{301}"), ok("la"), ok("ala"), ok("ala"), ok("ala"), ok("ae\u{301}a"), ok("ae\u{301}"), ok("e\u{301}la"),
    ];
    assert_eq!(got.iter().map(|g| g.1.clone()).collect::<Vec<_>>(), want);
}

/// Yalnız metin kipinde de aksan harfiyle birlikte gider; kayıtlı çıktıda ikinci silme çalışır.
#[test]
fn text_only_accent_then_second_erase_on_the_output() {
    let dir = Dir::new("accent-twice");
    let Some(bytes) = arial_pdf("ae\u{301}la") else { return };
    let input = dir.write("in.pdf", &bytes);
    assert_eq!(erase_letters("first", &input, 1, 2, 1., Fill::TextOnly, "one.pdf"), Ok("ala".into()));
    assert_eq!(erase_letters("second", &dir.path("one.pdf"), 2, 3, 0., Fill::White, "two.pdf"), Ok("aa".into()));
}

/// Gömülü Arial: `V` üstünde sıfır ilerlemeli birleşen aksan.
#[test]
fn embedded_zero_advance_accent_goes_with_its_letter() {
    let dir = Dir::new("arial-accent");
    let Some(bytes) = arial_pdf("V\u{301}") else { return };
    let input = dir.write("in.pdf", &bytes);
    assert_eq!(erase_letters("arial-accent", &input, 0, 1, 1., Fill::White, "out.pdf"), Ok(String::new()));
}

/// Eğik harfin taşan mürekkebi, yükseltilmiş ve konturlu metin: komşu sözcük silinince yerinde kalır.
#[test]
fn overhanging_ink_beside_the_marked_word_stays() {
    for (tag, content) in [
        ("italic", &b"BT /F2 20 Tf 72 700 Td (ff) Tj /F1 20 Tf (Veli) Tj ET"[..]),
        ("rise-stroke", b"BT /F1 20 Tf 72 700 Td 8 Ts 2 Tr 50 Tz (Ali) Tj 0 Ts 0 Tr 100 Tz ( Veli) Tj ET"),
    ] {
        let bytes = pdf(
            &[
                d("<< /Type /Catalog /Pages 2 0 R >>"),
                d("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
                d("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 5 0 R /F2 6 0 R >> >> /Contents 4 0 R >>"),
                s("", content),
                d(HELV),
                d("<< /Type /Font /Subtype /Type1 /BaseFont /Times-Italic >>"),
            ],
            "",
        );
        erase_word_keeps_rest(tag, &bytes, "Veli");
    }
}

/// Aynalı ve olağan dikey metin reddedilmez, silinir.
#[test]
fn mirrored_and_vertical_text_is_erased() {
    let helvetica = |content: &[u8]| ctl(content, "", None);
    check_outcomes(vec![
        ("neg-tz", helvetica(b"BT /F1 20 Tf -100 Tz 300 700 Td (Veli) Tj ET"), r(289., 130., 7., 10.), "erased"),
        ("neg-size", helvetica(b"BT /F1 -20 Tf 300 700 Td (Veli) Tj ET"), r(289., 144., 7., 10.), "erased"),
        ("mirror-tm", helvetica(b"BT /F1 20 Tf -1 0 0 1 300 700 Tm (Veli) Tj ET"), r(289., 130., 7., 10.), "erased"),
        ("flip-tm", helvetica(b"BT /F1 20 Tf 1 0 0 -1 300 700 Tm (Veli) Tj ET"), r(303., 144., 7., 10.), "erased"),
        ("mirror-ctm", helvetica(b"-1 0 0 1 595 0 cm BT /F1 20 Tf 295 700 Td (Veli) Tj ET"), r(289., 130., 7., 10.), "erased"),
        ("vertical", vertical_pdf(-1000), r(295., 148., 12., 17.), "erased"),
    ]);
}

/// Type 3 `V`; `bbox` ve `width` gerçek mürekkepten (50..550 × 0..700) çok büyük olabilir.
fn boxed_type3(bbox: &str, width: i32) -> Vec<u8> {
    font_pdf(
        b"BT /F1 20 Tf 72 700 Td (V) Tj ET",
        &format!("<< /Type /Font /Subtype /Type3 /FontBBox [{bbox}] /FontMatrix [0.001 0 0 0.001 0 0] /CharProcs 6 0 R \
            /Encoding << /Differences [86 /V] >> /FirstChar 86 /LastChar 86 /Widths [{width}] >>"),
        vec![d("<< /V 7 0 R >>"), s("", format!("{width} 0 d0 50 0 500 700 re f").as_bytes())],
    )
}

fn oversized_boxes() -> [(&'static str, Vec<u8>); 3] {
    [
        ("tall", boxed_type3("0 0 600 9000", 600)),
        ("deep", boxed_type3("0 -9000 600 700", 600)),
        ("wide", boxed_type3("0 0 600 700", 6000)),
    ]
}

#[test]
fn oversized_font_box_does_not_hide_marked_ink() {
    let marks = [("full", r(72.5, 125., 11., 18.)), ("lower-half", r(72.5, 136., 11., 7.)), ("one-side", r(79.5, 130., 4., 10.))];
    for (name, bytes) in oversized_boxes() {
        for (part, mark) in marks {
            assert_eq!(mark_first_letter(&format!("{name}-{part}"), &bytes, mark), "erased", "{name} {part}");
        }
    }
}

/// Son kapı süzgeçten bağımsızdır: silinmemiş sayfada işaretli harfi kendisi görür, boş alanda görmez.
#[test]
fn painted_gate_sees_marked_ink_by_itself() {
    let mut cases: Vec<(&str, Vec<u8>, RectPt)> = oversized_boxes().into_iter().map(|(n, b)| (n, b, r(72.5, 125., 11., 18.))).collect();
    cases.extend([
        ("zero-width", type3_pdf(BT_VELI, "0.001", 0), r(74., 130., 7., 10.)),
        ("negative-width", type3_pdf(BT_VELI, "0.001", -600), r(76., 130., 6., 10.)),
        ("far-zero-width", type3_glyph_pdf(BT_VELI, "0.001", 0, "0 0 d0 100 0 500 700 re f -20000 0 10 10 re f"), r(74., 130., 7., 10.)),
        ("far-both-sides", type3_glyph_pdf(BT_VELI, "0.001", 600, "600 0 d0 5000 0 500 700 re f -4400 0 10 10 re f"), r(174., 130., 7., 10.)),
        ("vertical", vertical_pdf(-1000), r(295., 147., 10., 12.)),
    ]);
    for (tag, bytes, mark) in cases {
        let dir = Dir::new(&format!("gate-{tag}"));
        let doc = open_pdf(&dir.write("in.pdf", &bytes), None);
        let shown = |m: RectPt| mupdf::Rect::new(m.x, m.y, m.x + m.w, m.y + m.h);
        assert_eq!(doc.painted_glyph_in(0, &[shown(mark)]).unwrap().map(|h| h.0), Some(0), "{tag}");
        assert_eq!(doc.painted_glyph_in(0, &[shown(r(400., 400., 50., 50.))]).unwrap(), None, "{tag}");
    }
}

/// Alan sözcüğü x yüksekliğine kadar kaplar, aksanın mürekkebine ulaşmaz: aksan üstünde durduğu harfle gider.
#[test]
fn accent_follows_its_erased_letter() {
    let dir = Dir::new("accent-follows");
    let Some(bytes) = arial_pdf("ae\u{301}la") else { return };
    let mut ws = open(&dir.write("in.pdf", &bytes), None);
    ws.apply_draft(DraftOp::Add(vec![(0, r(72., 131.2, 37.8, 11.3), Fill::White)])).unwrap();
    ws.erase().unwrap();
    let out = dir.path("out.pdf");
    assert!(save_as(&mut ws, &out, false).unwrap().redaction_verified);
    assert!(flat(&open(&out, None).page_text(0).unwrap()).iter().all(|c| c.c.is_whitespace()));
}

/// Yalnız metin kipinde eğik harflerin yanındaki sözcük silinir.
#[test]
fn text_only_erase_beside_italic_overhang_succeeds() {
    let bytes = pdf(
        &[
            d("<< /Type /Catalog /Pages 2 0 R >>"),
            d("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
            d("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 5 0 R /F2 6 0 R >> >> /Contents 4 0 R >>"),
            s("", b"BT /F2 20 Tf 72 700 Td (ff) Tj /F1 20 Tf (Veli) Tj /F2 20 Tf (ff) Tj ET"),
            d(HELV),
            d("<< /Type /Font /Subtype /Type1 /BaseFont /Times-Italic >>"),
        ],
        "",
    );
    let dir = Dir::new("text-only-italic");
    let mut ws = open(&dir.write("in.pdf", &bytes), None);
    let area = word_rect(&flat(&ws.page_text(0).unwrap()), "Veli");
    ws.apply_draft(DraftOp::Add(vec![(0, area, Fill::TextOnly)])).unwrap();
    ws.erase().unwrap();
    let text: String = flat(&ws.page_text(0).unwrap()).iter().map(|c| c.c).filter(|c| !c.is_whitespace()).collect();
    assert_eq!(text, "ffff");
}

/// İzlenen örnek belgelerin her sayfasında ilk sözcüğün tam harf kutuları silinip kaydedilir. Beklenen retler 1.0.5'in
/// süzgeciyle de aynıdır; liste değişirse yeni bir ret var demektir.
#[test]
fn first_word_of_every_fixture_page_erases() {
    let mut got = Vec::new();
    for name in ["report.pdf", "book_12.pdf", "mixed.pdf", "rotated.pdf", "forms.pdf", "annots.pdf", "redact_personal.pdf",
        "redact_xobject.pdf", "redact_scan_ocr.pdf", "redact_textonly_art.pdf", "edit_shared_xobject.pdf"]
    {
        for fill in [Fill::White, Fill::TextOnly] {
            let dir = Dir::new(&format!("first-word-{name}-{fill:?}"));
            let mut ws = open(&dir.copy(name, "in.pdf"), None);
            let mut marks = Vec::new();
            for page in 0..ws.info().page_count {
                let chars = flat(&ws.page_text(page).unwrap());
                let Some(start) = chars.iter().position(|c| !c.c.is_whitespace()) else { continue };
                let end = chars[start..].iter().position(|c| c.c.is_whitespace()).map_or(chars.len(), |n| start + n);
                let (first, last) = (chars[start].quad, chars[end - 1].quad);
                let (x0, x1) = (first.ul.x.min(last.lr.x), first.ul.x.max(last.lr.x));
                let (y0, y1) = (first.ul.y.min(last.lr.y), first.ul.y.max(last.lr.y));
                marks.push((page, r(x0 + 0.5, y0 + 1., (x1 - x0 - 1.).max(1.), (y1 - y0 - 2.).max(1.)), fill));
            }
            if marks.is_empty() {
                continue;
            }
            ws.apply_draft(DraftOp::Add(marks)).unwrap();
            let result = ws.erase().map(|_| ()).and_then(|()| save_as(&mut ws, &dir.path("out.pdf"), false).map(|_| ()));
            if let Err(e) = result {
                got.push(format!("{name} {fill:?}: {e:?}"));
            }
        }
    }
    assert_eq!(got, [
        "forms.pdf White: RedactVerifyFailed",
        "forms.pdf TextOnly: RedactVerifyFailed",
        "redact_personal.pdf White: RedactVerifyFailed",
        "redact_personal.pdf TextOnly: RedactVerifyFailed",
        "redact_scan_ocr.pdf TextOnly: RedactRefused { draft: DraftId(1), reason: ImageText }",
    ]);
}

/// Aksan akışta `a`dan sonra gelir ama `TJ` ile `e`nin üstüne konmuştur: `a` silinince `e`nin aksanı yerinde kalır.
#[test]
fn accent_over_the_next_letter_stays_when_the_letter_before_it_is_erased() {
    let Some(bytes) = arial_tj(&[(0, "a"), (-556, "\u{301}"), (556, "el")]) else { return };
    let dir = Dir::new("accent-next");
    let input = dir.write("in.pdf", &bytes);
    assert_eq!(erase_letters("accent-next", &input, 0, 1, 0.5, Fill::White, "out.pdf"), Ok("\u{301}el".into()));
}

/// `TJ` boşluğundan sonra gelen aksan önceki sözcüğe ait değildir: sözcük reddedilmeden silinir.
#[test]
fn accent_after_a_gap_does_not_block_erasing_the_word_before() {
    let Some(bytes) = arial_tj(&[(0, "ea"), (-300, "\u{301}el")]) else { return };
    let dir = Dir::new("accent-gap");
    let input = dir.write("in.pdf", &bytes);
    let left = erase_letters("accent-gap", &input, 0, 2, 0., Fill::White, "out.pdf").unwrap();
    println!("accent-gap: {left:?}");
    assert!(left.ends_with("el") && !left.contains('a'), "{left:?}");
}

/// Döndürülmüş ve kırpma kutusu kaydırılmış sayfada son kapı tam olarak işaretli harfleri sayar.
#[test]
fn painted_gate_maps_areas_on_a_rotated_cropped_page() {
    let bytes = pdf(
        &[
            d("<< /Type /Catalog /Pages 2 0 R >>"),
            d("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
            d(&format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /CropBox [50 60 545 782] /Rotate 90 {FONT_RES} /Contents 4 0 R >>")),
            s("", b"BT /F1 20 Tf 120 600 Td (Veli) Tj ET"),
            d(HELV),
        ],
        "",
    );
    let dir = Dir::new("gate-rotated");
    let ws = open(&dir.write("in.pdf", &bytes), None);
    let src = &ws.sources[0];
    let (lines, rotation) = crate::redact::frame_lines_with(&src.doc, src.sizes[0], 0, false).unwrap();
    assert_eq!(rotation, 90);
    let hit = |rects: Vec<RectPt>| {
        let record = crate::drafts::Applied { rects, ..Default::default() };
        crate::redact::painted_left(&src.doc.inner, 0, rotation, &record).unwrap().map(|h| h.0)
    };
    let letters = flat(&lines);
    assert_eq!(letters.len(), 4);
    let nowhere = r(300., 300., 20., 20.);
    for c in &letters {
        let (x0, y0) = (c.quad.ul.x.min(c.quad.lr.x), c.quad.ul.y.min(c.quad.lr.y));
        let area = r(x0, y0, (c.quad.ul.x - c.quad.lr.x).abs(), (c.quad.ul.y - c.quad.lr.y).abs());
        assert_eq!(hit(vec![nowhere, area]), Some(1), "{}", c.c);
    }
    assert_eq!(hit(vec![nowhere]), None);
}
