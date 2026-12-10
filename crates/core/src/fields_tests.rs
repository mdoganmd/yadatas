//! Alan modeli ve geçmiş testleri (çalışma alanı düzeyi).
use crate::fields::{FieldKind, FieldValue, FieldView};
use crate::workspace::Workspace;
use crate::{CoreError, Mark, MarkOp, PointPt};
use mupdf::pdf::{PdfDocument, PdfObject};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures").join(name)
}

struct Temp(PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Deneme dosyasını değiştirip geçici klasöre kaydeder.
fn patched(name: &str, tag: &str, edit: impl FnOnce(&PdfDocument)) -> (Temp, PathBuf) {
    let dir = std::env::temp_dir().join(format!("pdf-fields-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let guard = Temp(dir.clone());
    let doc = PdfDocument::open(fixture(name).to_str().unwrap()).unwrap();
    edit(&doc);
    let out = dir.join(name);
    doc.save(out.to_str().unwrap()).unwrap();
    (guard, out)
}

fn forms() -> Workspace {
    Workspace::open(fixture("forms.pdf"), None).unwrap()
}

fn find(ws: &mut Workspace, page: u32, name: &str) -> FieldView {
    ws.fields(page).unwrap().fields.into_iter().find(|f| f.name == name).unwrap_or_else(|| panic!("no field {name}"))
}

fn text(s: &str) -> FieldValue {
    FieldValue::Text(s.into())
}

fn choice(values: &[&str]) -> FieldValue {
    FieldValue::Choice(values.iter().map(|s| (*s).into()).collect())
}

fn toggle(on: &str) -> FieldValue {
    FieldValue::Toggle(Some(on.into()))
}

fn set(ws: &mut Workspace, page: u32, name: &str, value: FieldValue) -> Result<crate::fields::SetFieldResult, CoreError> {
    let obj = find(ws, page, name).obj;
    ws.set_field(page, obj, value)
}

#[test]
fn formless_doc_form_info_loads_no_pages() {
    // `fields_read` içindeki bütün sayfa yükleme/arama yolları (`load_page`, `find_page`) bu sayacı artırır.
    let touched = || crate::fields_read::PAGE_LOADS.with(|c| c.get());
    let ws = Workspace::open(fixture("report.pdf"), None).unwrap();
    let mut forms = forms();
    let before = touched();
    let info = ws.form_info();
    assert!(!info.has_fields && !info.has_scripts && !info.xfa);
    assert!(forms.form_info().has_fields);
    assert_eq!(touched(), before, "form_info must not load or look up any page");
    // Sayaç gerçekten sayıyor: sayfa okumak (ve dizin kurmak) onu artırır.
    forms.fields(0).unwrap();
    assert!(touched() > before, "reading a page (and building the radio index) is counted");
}

#[test]
fn has_fields_ignores_signature_only_and_push_buttons() {
    let has = |n: &str| Workspace::open(fixture(n), None).unwrap().form_info().has_fields;
    assert!(!has("signed.pdf"), "signature-only document has no fillable fields");
    assert!(!has("plain_form.pdf"));
    assert!(has("forms.pdf"));
}

#[test]
fn reads_all_field_kinds() {
    let mut ws = forms();
    let fields = ws.fields(0).unwrap();
    assert!(!fields.skipped);
    let names: Vec<_> = fields.fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(
        names,
        ["adsoyad", "aciklama", "tckn", "posta", "kabul", "cinsiyet", "cinsiyet", "il", "ilce", "diller", "basvuruno", "gonder", "imza"]
    );
    let mut kind = |name| find(&mut ws, 0, name).kind;
    assert_eq!(kind("adsoyad"), FieldKind::Text { multiline: false, comb: false, max_len: None, password: false });
    assert!(matches!(kind("aciklama"), FieldKind::Text { multiline: true, .. }));
    assert!(matches!(kind("tckn"), FieldKind::Text { comb: true, max_len: Some(11), .. }));
    assert!(matches!(kind("posta"), FieldKind::Text { max_len: Some(5), .. }));
    assert_eq!(kind("kabul"), FieldKind::Checkbox { on: "Yes".into() });
    let radios: Vec<_> = fields.fields.iter().filter(|f| f.name == "cinsiyet").map(|f| f.kind.clone()).collect();
    assert_eq!(
        radios,
        [
            FieldKind::Radio { on: "K".into(), no_toggle_off: false, in_unison: false },
            FieldKind::Radio { on: "E".into(), no_toggle_off: false, in_unison: false },
        ]
    );
    let FieldKind::Combo { options, editable } = kind("il") else { panic!("il is a combo") };
    assert!(!editable);
    let exports: Vec<_> = options.iter().map(|o| o.export.as_str()).collect();
    assert_eq!(exports, ["Adana", "Ankara", "Antalya", "Bursa", "İstanbul"]);
    assert!(matches!(kind("ilce"), FieldKind::Combo { editable: true, .. }));
    assert!(matches!(kind("diller"), FieldKind::List { multi: true, .. }));
    let ro = find(&mut ws, 0, "basvuruno");
    assert!(ro.readonly);
    assert_eq!(ro.value, text("BSV-2026-0418"));
    assert_eq!(find(&mut ws, 0, "gonder").kind, FieldKind::Button);
    assert_eq!(find(&mut ws, 0, "imza").kind, FieldKind::Signature);
    assert_eq!(find(&mut ws, 0, "kabul").value, FieldValue::Toggle(None));
    let second: Vec<_> = ws.fields(1).unwrap().fields.iter().map(|f| f.name.clone()).collect();
    assert_eq!(second, ["adsoyad"]);
}

#[test]
fn field_rects_follow_rotation() {
    let truth = |page: i32, name: &str| {
        let doc = PdfDocument::open(fixture("forms_rotated.pdf").to_str().unwrap()).unwrap();
        let page = doc.load_pdf_page(page).unwrap();
        let bounds = page.bounds().unwrap();
        let w = page.widgets().find(|w| w.name().ok().flatten().as_deref() == Some(name)).unwrap();
        let r = w.annotation().rect().unwrap();
        crate::RectPt { x: r.x0 - bounds.x0, y: r.y0 - bounds.y0, w: r.x1 - r.x0, h: r.y1 - r.y0 }
    };
    let near = |a: crate::RectPt, b: crate::RectPt| {
        [(a.x, b.x), (a.y, b.y), (a.w, b.w), (a.h, b.h)].iter().all(|(p, q)| (p - q).abs() <= 0.5)
    };
    for (page, name) in [(0u32, "yazi90"), (0, "onay90"), (1, "yazi270"), (1, "onay270")] {
        let mut ws = Workspace::open(fixture("forms_rotated.pdf"), None).unwrap();
        let size = ws.info().pages[page as usize];
        let want = truth(page as i32, name);
        let got = find(&mut ws, page, name).rect;
        assert!(near(got, want), "{name}: {got:?} vs {want:?}");
        // Görünümde ek 90° döndürme.
        let mut list = ws.list.clone();
        list[page as usize].rotation = 90;
        ws.apply(list).unwrap();
        let want = crate::text::rotate_rect(want, crate::SizePt { width: size.width, height: size.height }, 90);
        let got = find(&mut ws, page, name).rect;
        assert!(near(got, want), "{name} +90: {got:?} vs {want:?}");
    }
}

#[test]
fn set_text_field_is_one_history_step() {
    let mut ws = forms();
    assert!(!ws.info().can_undo);
    let result = set(&mut ws, 0, "adsoyad", text("Ayşe Yılmaz")).unwrap();
    assert!(result.info.can_undo && result.info.has_marks);
    assert_eq!(result.fields.iter().find(|f| f.name == "adsoyad").unwrap().value, text("Ayşe Yılmaz"));
    // Aynı değer yeniden gelirse adım eklenmez.
    set(&mut ws, 0, "adsoyad", text("Ayşe Yılmaz")).unwrap();
    assert!(!ws.undo().unwrap().can_undo, "exactly one step");
    assert_eq!(find(&mut ws, 0, "adsoyad").value, text(""));
    assert!(!ws.info().has_marks);
    ws.redo().unwrap();
    assert_eq!(find(&mut ws, 0, "adsoyad").value, text("Ayşe Yılmaz"));
}

#[test]
fn undo_redo_fields_marks_and_pages_together() {
    let mut ws = forms();
    ws.apply_mark(0, MarkOp::Add(Mark::Note { at: PointPt { x: 10., y: 10. }, text: "n".into(), created: String::new() })).unwrap();
    set(&mut ws, 0, "adsoyad", text("A")).unwrap();
    ws.apply(vec![ws.list[1]]).unwrap();
    ws.undo().unwrap();
    assert_eq!(ws.list.len(), 2);
    assert_eq!(find(&mut ws, 0, "adsoyad").value, text("A"));
    assert_eq!(ws.marks(0).unwrap().marks.len(), 1);
    ws.undo().unwrap();
    assert_eq!(find(&mut ws, 0, "adsoyad").value, text(""));
    assert_eq!(ws.marks(0).unwrap().marks.len(), 1);
    ws.undo().unwrap();
    assert!(ws.marks(0).unwrap().marks.is_empty());
    assert!(!ws.info().has_marks);
    for _ in 0..3 {
        ws.redo().unwrap();
    }
    assert_eq!(ws.list.len(), 1);
    assert_eq!(find(&mut ws, 0, "adsoyad").value, text("A"));
}

#[test]
fn same_name_fields_change_together() {
    let mut ws = forms();
    set(&mut ws, 0, "adsoyad", text("Ali")).unwrap();
    assert_eq!(find(&mut ws, 1, "adsoyad").value, text("Ali"));
    set(&mut ws, 1, "adsoyad", text("Veli")).unwrap();
    assert_eq!(find(&mut ws, 0, "adsoyad").value, text("Veli"));
    // Tek geri alma adımı hepsini geri getirir.
    ws.undo().unwrap();
    assert_eq!(find(&mut ws, 0, "adsoyad").value, text("Ali"));
    assert_eq!(find(&mut ws, 1, "adsoyad").value, text("Ali"));
}

#[test]
fn same_name_field_bumps_every_page_key() {
    let mut ws = forms();
    let before = ws.info().keys;
    let after = set(&mut ws, 0, "adsoyad", text("Ali")).unwrap().info.keys;
    assert_ne!(after[0], before[0]);
    assert_ne!(after[1], before[1], "the same-name field on page 2 changed too");
    let undone = ws.undo().unwrap().keys;
    assert_ne!(undone[0], after[0]);
    assert_ne!(undone[1], after[1]);
    // Başka adın düzenlenmesi yalnız o sayfayı etkiler.
    let k = ws.info().keys;
    let changed = set(&mut ws, 0, "posta", text("06000")).unwrap().info.keys;
    assert_ne!(changed[0], k[0]);
    assert_eq!(changed[1], k[1]);
}

fn selected(ws: &mut Workspace) -> Vec<bool> {
    ws.fields(0).unwrap().fields.iter().filter(|f| f.name == "cinsiyet").map(|f| {
        let FieldKind::Radio { on, .. } = &f.kind else { panic!() };
        f.value == FieldValue::Toggle(Some(on.clone()))
    }).collect()
}

#[test]
fn radio_group_single_selection() {
    let mut ws = forms();
    let kids: Vec<_> = ws.fields(0).unwrap().fields.into_iter().filter(|f| f.name == "cinsiyet").collect();
    assert_eq!(selected(&mut ws), [false, false]);
    ws.set_field(0, kids[0].obj, toggle("K")).unwrap();
    assert_eq!(selected(&mut ws), [true, false]);
    ws.set_field(0, kids[1].obj, toggle("E")).unwrap();
    assert_eq!(selected(&mut ws), [false, true]);
    // Başka kutunun açık durum adı reddedilir.
    assert_eq!(ws.set_field(0, kids[0].obj, toggle("E")).unwrap_err(), CoreError::InvalidField);
    // Seçili kutuya ikinci tık (kapatma) grubu kapatır.
    ws.set_field(0, kids[1].obj, FieldValue::Toggle(None)).unwrap();
    assert_eq!(selected(&mut ws), [false, false]);
}

#[test]
fn checkbox_toggle_off_and_no_toggle_off() {
    let mut ws = forms();
    assert!(set(&mut ws, 0, "kabul", toggle("Yes")).unwrap().info.has_marks);
    assert_eq!(find(&mut ws, 0, "kabul").value, toggle("Yes"));
    let off = set(&mut ws, 0, "kabul", FieldValue::Toggle(None)).unwrap();
    assert!(!off.info.has_marks && ws.field_snapshot_is_empty(), "back to the original value");
    assert_eq!(set(&mut ws, 0, "kabul", toggle("Evet")).unwrap_err(), CoreError::InvalidField);

    let (_dir, path) = patched("forms.pdf", "notoggle", |doc| {
        let mut radio = doc.xref_object(27).unwrap().unwrap();
        radio.dict_put("Ff", PdfObject::new_int(32768 | 16384).unwrap()).unwrap();
    });
    let mut ws = Workspace::open(path, None).unwrap();
    let kid = ws.fields(0).unwrap().fields.into_iter().find(|f| f.name == "cinsiyet").unwrap();
    assert!(matches!(kid.kind, FieldKind::Radio { no_toggle_off: true, .. }));
    ws.set_field(0, kid.obj, toggle("K")).unwrap();
    ws.set_field(0, kid.obj, FieldValue::Toggle(None)).unwrap();
    assert_eq!(selected(&mut ws), [true, false], "NoToggleToOff keeps the selection");
    assert!(!ws.undo().unwrap().can_undo, "the second click was not a step");
}

#[test]
fn max_len_rejected() {
    let mut ws = forms();
    assert_eq!(set(&mut ws, 0, "posta", text("123456")).unwrap_err(), CoreError::InvalidField);
    // Sınır karakter sayısıyladır, bayt değil.
    set(&mut ws, 0, "posta", text("ğğğğğ")).unwrap();
    assert_eq!(set(&mut ws, 0, "tckn", text("123456789012")).unwrap_err(), CoreError::InvalidField);
    set(&mut ws, 0, "tckn", text("12345678901")).unwrap();
    assert_eq!(set(&mut ws, 0, "adsoyad", text(&"a".repeat(10_001))).unwrap_err(), CoreError::InvalidField);
}

#[test]
fn choice_outside_options_rejected_unless_editable() {
    let mut ws = forms();
    assert_eq!(set(&mut ws, 0, "il", choice(&["Mersin"])).unwrap_err(), CoreError::InvalidField);
    set(&mut ws, 0, "il", choice(&["İstanbul"])).unwrap();
    assert_eq!(find(&mut ws, 0, "il").value, choice(&["İstanbul"]));
    set(&mut ws, 0, "ilce", choice(&["Beşiktaş"])).unwrap();
    assert_eq!(find(&mut ws, 0, "ilce").value, choice(&["Beşiktaş"]));
    assert_eq!(set(&mut ws, 0, "diller", choice(&["Japonca"])).unwrap_err(), CoreError::InvalidField);
}

#[test]
fn multi_select_only_when_allowed() {
    let mut ws = forms();
    set(&mut ws, 0, "diller", choice(&["Almanca", "Turkce"])).unwrap();
    assert_eq!(find(&mut ws, 0, "diller").value, choice(&["Turkce", "Almanca"]), "option order");
    assert_eq!(set(&mut ws, 0, "il", choice(&["Adana", "Ankara"])).unwrap_err(), CoreError::InvalidField);
    assert_eq!(set(&mut ws, 0, "adsoyad", choice(&["x"])).unwrap_err(), CoreError::InvalidField);
}

#[test]
fn stale_object_number_with_other_field_name_is_rejected() {
    let mut ws = forms();
    let a = find(&mut ws, 0, "adsoyad");
    let b = find(&mut ws, 0, "aciklama");
    let class = crate::fields::class_of_name("text").unwrap();
    // Numara adsoyad'ın, ama arayüz aciklama sanıyor (kayıt numaraları değiştirmiş): yazılmaz, geçmiş adımı yok.
    assert_eq!(ws.set_field_expect(0, a.obj, text("x"), Some((b.name.as_str(), class))).unwrap_err(), CoreError::FieldNotFound);
    assert_eq!(ws.set_field_expect(0, a.obj, text("x"), Some((a.name.as_str(), crate::fields::class_of_name("checkbox").unwrap()))).unwrap_err(), CoreError::FieldNotFound);
    assert!(!ws.info().can_undo);
    ws.set_field_expect(0, a.obj, text("x"), Some((a.name.as_str(), class))).unwrap();
    assert!(ws.info().can_undo);
}

#[test]
fn readonly_button_signature_rejected() {
    let mut ws = forms();
    assert_eq!(set(&mut ws, 0, "basvuruno", text("x")).unwrap_err(), CoreError::InvalidField);
    assert_eq!(set(&mut ws, 0, "gonder", text("x")).unwrap_err(), CoreError::InvalidField);
    assert_eq!(set(&mut ws, 0, "imza", text("x")).unwrap_err(), CoreError::InvalidField);
    assert_eq!(ws.set_field(0, 999_999, text("x")).unwrap_err(), CoreError::FieldNotFound);
    assert!(!ws.info().can_undo);
}

#[test]
fn value_back_to_original_leaves_snapshot_empty() {
    let mut ws = forms();
    set(&mut ws, 0, "adsoyad", text("Ali")).unwrap();
    assert!(!ws.field_snapshot_is_empty());
    let back = set(&mut ws, 0, "adsoyad", text("")).unwrap();
    assert!(ws.field_snapshot_is_empty());
    assert!(!back.info.has_marks);
    assert!(back.info.can_undo, "going back is still a step");
}

#[test]
fn delete_page_then_undo_restores_field_values() {
    let mut ws = forms();
    set(&mut ws, 0, "posta", text("06000")).unwrap();
    let kept = ws.list[1];
    ws.apply(vec![kept]).unwrap();
    assert!(!ws.info().has_marks, "the only edited field is on a deleted page");
    ws.undo().unwrap();
    assert!(ws.info().has_marks);
    assert_eq!(find(&mut ws, 0, "posta").value, text("06000"));
}

#[test]
fn duplicate_page_refs_share_field_values() {
    let mut ws = forms();
    let first = ws.list[0];
    ws.apply(vec![first, first]).unwrap();
    // Yalnız ilk kopya doldurulur; ikincisi kayıtta düşeceği için salt okunurdur.
    set(&mut ws, 0, "adsoyad", text("Ali")).unwrap();
    assert_eq!(find(&mut ws, 1, "adsoyad").value, text("Ali"));
    let keys = ws.info().keys;
    assert_ne!(keys[0], keys[1], "the read-only copy must not reuse the fillable copy's cache key");
}

#[test]
fn broken_field_skipped_and_flagged() {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut ws = Workspace::open(fixture("forms_broken.pdf"), None).unwrap();
        let info = ws.form_info();
        let fields = ws.fields(0).unwrap();
        let names: Vec<_> = fields.fields.iter().map(|f| f.name.clone()).collect();
        // Dizin kurulumu da (Kids döngüsü) takılmamalı.
        let ok = ws.set_field(0, fields.fields[0].obj, text("Değişti")).is_ok();
        let _ = tx.send((names, fields.skipped, info.has_scripts, ok));
    });
    let (names, skipped, scripts, ok) = rx.recv_timeout(Duration::from_secs(60)).expect("forms_broken.pdf must not hang");
    assert_eq!(names, ["saglam"]);
    assert!(skipped);
    assert!(!scripts && ok);
}

fn tab_names(ws: &mut Workspace) -> Vec<String> {
    let mut fields: Vec<_> = ws.fields(0).unwrap().fields.into_iter().filter(|f| f.tab != u32::MAX).collect();
    fields.sort_by_key(|f| f.tab);
    assert!(fields.iter().enumerate().all(|(i, f)| f.tab == i as u32), "ranks are consecutive");
    fields.into_iter().map(|f| f.name).collect()
}

#[test]
fn tab_order_rows_and_annots() {
    let natural = ["adsoyad", "aciklama", "tckn", "posta", "kabul", "cinsiyet", "cinsiyet", "il", "ilce", "diller"];
    assert_eq!(tab_names(&mut forms()), natural);
    let reverse = |doc: &PdfDocument| {
        let mut page = doc.find_page(0).unwrap();
        let annots = page.get_dict("Annots").unwrap().unwrap();
        let items: Vec<_> = annots.array_iter().unwrap().map(Result::unwrap).collect();
        let mut array = doc.new_array().unwrap();
        for item in items.into_iter().rev() {
            array.array_push(item).unwrap();
        }
        page.dict_put("Annots", array).unwrap();
    };
    let (_a, path) = patched("forms.pdf", "tab-rev", reverse);
    let mut reversed: Vec<_> = natural.iter().map(|s| (*s).to_string()).collect();
    reversed.reverse();
    assert_eq!(tab_names(&mut Workspace::open(path, None).unwrap()), reversed);
    let (_b, path) = patched("forms.pdf", "tab-rows", |doc| {
        reverse(doc);
        let mut page = doc.find_page(0).unwrap();
        page.dict_put("Tabs", PdfObject::new_name("R").unwrap()).unwrap();
    });
    assert_eq!(tab_names(&mut Workspace::open(path, None).unwrap()), natural, "row order, top to bottom");
    let (_c, path) = patched("forms.pdf", "tab-cols", |doc| {
        let mut page = doc.find_page(0).unwrap();
        page.dict_put("Tabs", PdfObject::new_name("C").unwrap()).unwrap();
    });
    let columns = tab_names(&mut Workspace::open(path, None).unwrap());
    assert_eq!(columns.last().map(String::as_str), Some("cinsiyet"), "the second radio is the only field in the right column");
    assert_eq!(&columns[..3], &natural[..3]);
}

#[test]
fn has_scripts_detected() {
    let info = |name| Workspace::open(fixture(name), None).unwrap().form_info();
    assert!(info("forms_js.pdf").has_scripts);
    assert!(!info("forms.pdf").has_scripts);
    assert!(!info("forms.pdf").xfa);
    assert!(info("forms_noap.pdf").has_fields && !info("forms_noap.pdf").has_scripts);
    assert!(!info("plain_form.pdf").has_fields);
}

// ---- İnceleme düzeltmeleri: elle kurulan küçük PDF'lerle ----

/// `objs[i]`, `i + 1` numaralı nesnenin gövdesidir (1 = katalog).
fn raw_pdf(objs: &[String]) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (i, body) in objs.iter().enumerate() {
        offsets.push(out.len());
        let text = format!("{} 0 obj\n{body}\nendobj\n", i + 1);
        // Latin-1 aralığındaki karakterler tek bayt olur (akış gövdesine 0x80 gibi bayt koymak için).
        if text.chars().all(|c| u32::from(c) <= 0xFF) {
            out.extend(text.chars().map(|c| c as u8));
        } else {
            out.extend(text.bytes());
        }
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).bytes());
    for offset in offsets {
        out.extend(format!("{offset:010} 00000 n \n").bytes());
    }
    out.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).bytes());
    out
}

fn raw_file(tag: &str, objs: &[String]) -> (Temp, PathBuf) {
    static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("pdf-fields-raw-{tag}-{n}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("doc.pdf");
    std::fs::write(&path, raw_pdf(objs)).unwrap();
    (Temp(dir), path)
}

/// Tek sayfalı form: 1 katalog, 2 sayfa ağacı, 3 sayfa; `rest` 4 numaradan başlar.
fn form_doc(page_extra: &str, annots: &str, rest: Vec<String>) -> Vec<String> {
    let mut objs = vec![
        format!("<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [{annots}] /DA (/Helv 0 Tf 0 g) >> >>"),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Annots [{annots}] {page_extra} >>"),
    ];
    objs.extend(rest);
    objs
}

fn xobj(w: u32, h: u32, content: &str) -> String {
    format!("<< /Type /XObject /Subtype /Form /BBox [0 0 {w} {h}] /Length {} >>\nstream\n{content}\nendstream", content.len())
}

fn tx(name: &str, rect: &str, extra: &str) -> String {
    format!("<< /Type /Annot /Subtype /Widget /FT /Tx /T ({name}) /Rect [{rect}] /F 4 {extra} >>")
}

fn open_raw(tag: &str, objs: Vec<String>) -> (Temp, Workspace) {
    let (guard, path) = raw_file(tag, &objs);
    (guard, Workspace::open(path, None).unwrap())
}

fn picks(ws: &mut Workspace, name: &str) -> Vec<bool> {
    ws.fields(0).unwrap().fields.iter().filter(|f| f.name == name).map(|f| matches!(f.value, FieldValue::Toggle(Some(_)))).collect()
}

fn objs_of(ws: &mut Workspace, name: &str) -> Vec<i32> {
    ws.fields(0).unwrap().fields.iter().filter(|f| f.name == name).map(|f| f.obj).collect()
}

/// Hiç bitmeyen bir okuma testi kilitlemesin.
fn within_timeout<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(Duration::from_secs(60)).expect("must not hang")
}

#[test]
fn zero_area_signature_dropped_without_skipping() {
    let sig = "<< /Type /Annot /Subtype /Widget /FT /Sig /T (imza) /Rect [0 0 0 0] /F 4 >>".to_string();
    let objs = form_doc("", "4 0 R 5 0 R", vec![sig, tx("a", "72 700 200 720", "")]);
    let (_g, mut ws) = open_raw("zero", objs);
    let result = ws.fields(0).unwrap();
    assert_eq!(result.fields.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["a"]);
    assert!(!result.skipped, "an empty box is not an error");
}

#[test]
fn hidden_and_noview_widgets_are_not_offered() {
    let flagged = |name: &str, f: u32| format!("<< /Type /Annot /Subtype /Widget /FT /Tx /T ({name}) /Rect [72 700 200 720] /F {f} >>");
    let objs = form_doc("", "4 0 R 5 0 R 6 0 R", vec![flagged("gizli", 2), flagged("gorunmez", 32), flagged("gorunur", 4)]);
    let (_g, mut ws) = open_raw("hidden", objs);
    let result = ws.fields(0).unwrap();
    assert_eq!(result.fields.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["gorunur"]);
    assert!(!result.skipped);
}

/// 4 numara: görünüm; 5 ve 6: iki kutu; 7: üst alan.
fn button_group(flags: u32, value: &str, kids: [(&str, &str); 2]) -> Vec<String> {
    let kid = |(on, state): (&str, &str), rect: &str| {
        format!("<< /Type /Annot /Subtype /Widget /Parent 7 0 R /Rect [{rect}] /F 4 /AS /{state} /AP << /N << /{on} 4 0 R /Off 4 0 R >> >> >>")
    };
    vec![
        xobj(10, 10, "0 g"),
        kid(kids[0], "72 700 90 718"),
        kid(kids[1], "120 700 138 718"),
        format!("<< /FT /Btn /Ff {flags} /T (g) {value} /Kids [5 0 R 6 0 R] >>"),
    ]
}

fn group_ws(tag: &str, flags: u32, value: &str, kids: [(&str, &str); 2]) -> (Temp, Workspace) {
    open_raw(tag, form_doc("", "5 0 R 6 0 R", button_group(flags, value, kids)))
}

const RADIO: u32 = 32768;
const UNISON: u32 = 33_554_432;

#[test]
fn checkbox_group_with_different_on_states() {
    // Evet/Hayır kutuları: aynı ad, farklı açık durum; yalnız /V ile eşleşen kutu işaretli.
    let (_g, mut ws) = group_ws("cbgroup", 0, "/V /No", [("Yes", "Off"), ("No", "No")]);
    assert_eq!(picks(&mut ws, "g"), [false, true]);
    let kids = objs_of(&mut ws, "g");
    ws.set_field(0, kids[0], toggle("Yes")).unwrap();
    assert_eq!(picks(&mut ws, "g"), [true, false], "each box can be selected");
    assert!(!ws.undo().unwrap().can_undo);
    assert_eq!(picks(&mut ws, "g"), [false, true]);
    ws.set_field(0, kids[1], FieldValue::Toggle(None)).unwrap();
    assert_eq!(picks(&mut ws, "g"), [false, false]);
    // Seçili olmayan kutuya "kapat" değişiklik değil.
    let before = ws.info().keys;
    assert_eq!(ws.set_field(0, kids[0], FieldValue::Toggle(None)).unwrap().info.keys, before);
    ws.set_field(0, kids[1], toggle("No")).unwrap();
    assert_eq!(picks(&mut ws, "g"), [false, true]);
    assert!(ws.field_snapshot_is_empty(), "back to the original value");
}

#[test]
fn radio_group_value_comes_from_as_without_v() {
    let (_g, mut ws) = group_ws("radioas", RADIO, "", [("K", "Off"), ("E", "E")]);
    assert_eq!(picks(&mut ws, "g"), [false, true], "the kid whose /AS is not Off is selected");
    assert!(!ws.info().has_marks);
    let kids = objs_of(&mut ws, "g");
    ws.set_field(0, kids[0], toggle("K")).unwrap();
    assert_eq!(picks(&mut ws, "g"), [true, false]);
    assert!(ws.info().has_marks);
    // Özgün seçime dönüş anlık görüntüyü boşaltır.
    ws.set_field(0, kids[1], toggle("E")).unwrap();
    assert_eq!(picks(&mut ws, "g"), [false, true]);
    assert!(ws.field_snapshot_is_empty() && !ws.info().has_marks);
}

#[test]
fn radios_sharing_an_on_state_are_chosen_by_widget() {
    let (_g, mut ws) = group_ws("radiosame", RADIO, "/V /A", [("A", "A"), ("A", "Off")]);
    assert_eq!(picks(&mut ws, "g"), [true, false], "only the kid with /AS /A is selected");
    let kids = objs_of(&mut ws, "g");
    ws.set_field(0, kids[1], toggle("A")).unwrap();
    assert_eq!(picks(&mut ws, "g"), [false, true], "switching works");
    ws.set_field(0, kids[0], toggle("A")).unwrap();
    assert_eq!(picks(&mut ws, "g"), [true, false]);
    assert!(ws.field_snapshot_is_empty(), "back to the original choice");
    // RadiosInUnison: aynı açık durumdaki kutular birlikte açılır.
    let (_h, mut unison) = group_ws("radiounison", RADIO | UNISON, "/V /A", [("A", "A"), ("A", "Off")]);
    assert_eq!(picks(&mut unison, "g"), [true, true]);
}

#[test]
fn toggle_off_on_unselected_radio_is_a_no_op() {
    let mut ws = forms();
    let kids: Vec<_> = ws.fields(0).unwrap().fields.into_iter().filter(|f| f.name == "cinsiyet").collect();
    ws.set_field(0, kids[0].obj, toggle("K")).unwrap();
    let keys = ws.set_field(0, kids[1].obj, FieldValue::Toggle(None)).unwrap();
    assert_eq!(selected(&mut ws), [true, false], "the other kid's selection is untouched");
    assert!(keys.info.can_undo);
    assert!(!ws.undo().unwrap().can_undo, "the no-op added no step");
}

#[test]
fn field_tree_cycles_and_long_chains_are_skipped_not_followed() {
    let (names, skipped, edited) = within_timeout(|| {
        let mut rest = vec![
            tx("x", "72 600 200 620", "/Parent 5 0 R").replace("/T (x) ", ""), // 4: dörtten beşe döngü
            "<< /T (p) /Parent 4 0 R >>".into(),                               // 5
            tx("t", "72 630 200 650", "").replace("/T (t) ", ""),               // 6: /T yok
            tx("z", "72 660 200 680", "/Parent 8 0 R").replace("/T (z) ", ""), // 7: uzun zincir
        ];
        for k in 8..=48 {
            rest.push(if k < 48 { format!("<< /Parent {} 0 R >>", k + 1) } else { "<< /T (tepe) >>".into() });
        }
        rest.push(tx("ok", "72 700 200 720", "")); // 49
        rest.push(tx("d", "72 730 200 750", "/Parent 51 0 R").replace("/T (d) ", "")); // 50: kısa zincir
        rest.push("<< /Parent 52 0 R >>".into()); // 51
        rest.push("<< /T (derin) >>".into()); // 52
        let (_g, mut ws) = open_raw("tree", form_doc("", "4 0 R 6 0 R 7 0 R 49 0 R 50 0 R", rest));
        let result = ws.fields(0).unwrap();
        let obj = result.fields.iter().find(|f| f.name == "ok").unwrap().obj;
        let edited = ws.set_field(0, obj, text("v")).is_ok();
        (result.fields.iter().map(|f| f.name.clone()).collect::<Vec<_>>(), result.skipped, edited)
    });
    assert_eq!(names, ["ok", "derin"]);
    assert!(skipped && edited);
}

#[test]
fn unreadable_options_and_empty_on_state() {
    let combo = "<< /Type /Annot /Subtype /Widget /FT /Ch /Ff 131072 /T (c) /Rect [72 700 200 720] /F 4 /Opt [5 /Nm (a) [(x) 7] [8 (y)] [(p) (Etiket)]] >>".to_string();
    let kid = "<< /Type /Annot /Subtype /Widget /Parent 6 0 R /Rect [72 600 90 618] /F 4 >>".to_string();
    let parent = format!("<< /FT /Btn /Ff {RADIO} /T (r) /Kids [5 0 R] /Opt [()] >>");
    let (_g, mut ws) = open_raw("opt", form_doc("", "4 0 R 5 0 R", vec![combo, kid, parent]));
    let result = ws.fields(0).unwrap();
    assert_eq!(result.fields.len(), 1, "the radio whose on-state is empty is unreadable");
    assert!(result.skipped);
    let FieldKind::Combo { options, .. } = &result.fields[0].kind else { panic!("a combo") };
    let got: Vec<_> = options.iter().map(|o| (o.export.as_str(), o.label.as_str())).collect();
    assert_eq!(got, [("a", "a"), ("x", "x"), ("p", "Etiket")], "non-string items are dropped");
}

fn tab_doc(page_extra: &str, rects: [&str; 3]) -> Workspace {
    let rest = vec![tx("a", rects[0], ""), tx("b", rects[1], ""), tx("c", rects[2], "")];
    open_raw(&format!("tab{}", page_extra.len()), form_doc(page_extra, "4 0 R 5 0 R 6 0 R", rest)).1
}

#[test]
fn tab_order_tolerates_different_heights_in_a_row() {
    // a ve b aynı satırda ama b'nin üstü 5 pt aşağıda ve daha kısa; c ayrı satır.
    let rows = ["300 742 400 772", "72 752 120 767", "72 600 100 620"];
    assert_eq!(tab_names(&mut tab_doc("/Tabs /R", rows)), ["b", "a", "c"]);
    // Sütun sırası: b'nin sol kenarı a'dan 12 pt solda ama aynı sütun.
    let cols = ["72 742 172 762", "60 622 100 642", "300 742 400 762"];
    assert_eq!(tab_names(&mut tab_doc("/Tabs /C", cols)), ["a", "b", "c"]);
    // Sayfanın kendi /Rotate'inden sonraki (görünen) koordinatlar: 90° sayfada satır = aynı x.
    let turned = ["72 300 102 340", "75 72 90 100", "200 72 230 100"];
    assert_eq!(tab_names(&mut tab_doc("/Tabs /R /Rotate 90", turned)), ["b", "a", "c"]);
}

#[test]
fn text_stream_value_is_read() {
    let stream = "<< /Length 3 >>\nstream\n\u{80}bc\nendstream".to_string();
    let objs = form_doc("", "5 0 R", vec![stream, tx("s", "72 700 200 720", "/V 4 0 R")]);
    let (_g, mut ws) = open_raw("vstream", objs);
    assert_eq!(find(&mut ws, 0, "s").value, text("\u{2022}bc"));
}

#[test]
fn single_line_text_rejects_line_breaks() {
    let mut ws = forms();
    assert_eq!(set(&mut ws, 0, "adsoyad", text("a\nb")).unwrap_err(), CoreError::InvalidField);
    assert_eq!(set(&mut ws, 0, "adsoyad", text("a\rb")).unwrap_err(), CoreError::InvalidField);
    set(&mut ws, 0, "aciklama", text("a\nb")).unwrap();
}

#[test]
fn combo_accepts_an_exact_option_before_normalising() {
    // Seçenek dışa aktarma değeri bileşik biçimde (e + birleşen vurgu); NFC'ye çevrilirse eşleşmezdi.
    let combo = "<< /Type /Annot /Subtype /Widget /FT /Ch /Ff 131072 /T (c) /Rect [72 700 200 720] /F 4 /Opt [<FEFF00650301>] >>".to_string();
    let (_g, mut ws) = open_raw("nfc", form_doc("", "4 0 R", vec![combo]));
    let decomposed = "e\u{301}".to_string();
    set(&mut ws, 0, "c", FieldValue::Choice(vec![decomposed.clone()])).unwrap();
    assert_eq!(find(&mut ws, 0, "c").value, FieldValue::Choice(vec![decomposed]));
    assert_eq!(set(&mut ws, 0, "c", choice(&["z"])).unwrap_err(), CoreError::InvalidField);
}

#[test]
fn same_name_of_another_kind_does_not_leak_values() {
    let check = "<< /Type /Annot /Subtype /Widget /FT /Btn /T (d) /Rect [72 650 90 668] /F 4 >>".to_string();
    let objs = form_doc("", "4 0 R 5 0 R", vec![tx("d", "72 700 200 720", ""), check]);
    let (_g, mut ws) = open_raw("collide", objs);
    let obj = ws.fields(0).unwrap().fields.iter().find(|f| matches!(f.kind, FieldKind::Text { .. })).unwrap().obj;
    ws.set_field(0, obj, text("x")).unwrap();
    let fields = ws.fields(0).unwrap().fields;
    let boxed = fields.iter().find(|f| matches!(f.kind, FieldKind::Checkbox { .. })).unwrap();
    assert_eq!(boxed.value, FieldValue::Toggle(None), "the text value must not show on the checkbox");
    // Onay kutusunu düzenlemek bekleyen metin değerini ezmez.
    ws.set_field(0, boxed.obj, toggle("Yes")).unwrap();
    let fields = ws.fields(0).unwrap().fields;
    assert_eq!(fields.iter().find(|f| f.obj == obj).unwrap().value, text("x"));
    assert_eq!(fields.iter().find(|f| matches!(f.kind, FieldKind::Checkbox { .. })).unwrap().value, toggle("Yes"));
}

#[test]
fn same_name_checkbox_and_radio_do_not_share_toggle_values() {
    let check = "<< /Type /Annot /Subtype /Widget /FT /Btn /T (d) /Rect [72 650 90 668] /F 4 >>".to_string();
    let radio = format!(
        "<< /Type /Annot /Subtype /Widget /FT /Btn /Ff {RADIO} /T (d) /Rect [72 600 90 618] /F 4 /AP << /N << /Yes 4 0 R /Off 4 0 R >> >> >>"
    );
    let (_g, mut ws) = open_raw("collide2", form_doc("", "5 0 R 6 0 R", vec![xobj(10, 10, "0 g"), check, radio]));
    let fields = ws.fields(0).unwrap().fields;
    let boxed = fields.iter().find(|f| matches!(f.kind, FieldKind::Checkbox { .. })).unwrap().obj;
    ws.set_field(0, boxed, toggle("Yes")).unwrap();
    let fields = ws.fields(0).unwrap().fields;
    let radio = fields.iter().find(|f| matches!(f.kind, FieldKind::Radio { .. })).unwrap();
    assert_eq!(radio.value, FieldValue::Toggle(None), "the checkbox value must not select the radio");
}

#[test]
fn fields_that_would_be_lost_on_save_are_readonly() {
    // Aynı sayfanın ikinci kopyası.
    let mut ws = forms();
    let first = ws.list[0];
    ws.apply(vec![first, first]).unwrap();
    let first_copy = ws.fields(0).unwrap().fields;
    assert!(!first_copy.iter().any(|f| f.name == "adsoyad" && f.readonly));
    assert!(first_copy.iter().any(|f| f.tab != u32::MAX), "the first copy is tabbable");
    let copy = ws.fields(1).unwrap().fields;
    assert!(copy.iter().all(|f| f.tab == u32::MAX), "read-only copy fields are not in the tab order");
    let copy_name = copy.iter().find(|f| f.name == "adsoyad").unwrap();
    assert!(copy_name.readonly);
    assert_eq!(ws.set_field(1, copy_name.obj, text("x")).unwrap_err(), CoreError::InvalidField);
    // Başka belgeden eklenen sayfa.
    let mut ws = forms();
    let added = ws.add_source(fixture("forms.pdf"), None).unwrap();
    let mut list = ws.list.clone();
    list.push(crate::PageRef { source: added.source, page: 0, rotation: 0 });
    ws.apply(list).unwrap();
    let foreign = ws.fields(2).unwrap().fields;
    assert!(!foreign.is_empty() && foreign.iter().all(|f| f.readonly && f.tab == u32::MAX));
    assert!(!ws.fields(0).unwrap().fields.iter().any(|f| f.name == "adsoyad" && f.readonly));
    assert_eq!(ws.set_field(2, foreign[0].obj, text("x")).unwrap_err(), CoreError::InvalidField);
}

#[test]
fn set_field_releases_images_dropped_from_history() {
    let png = {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image::RgbaImage::new(4, 4)).write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        bytes.into_inner()
    };
    let mut ws = forms();
    let (image, _) = ws.add_image(png).unwrap();
    let rect = crate::RectPt { x: 10., y: 10., w: 20., h: 20. };
    let placed = ws.apply_mark(0, MarkOp::Add(Mark::Signature { rect, image, upright: 0 })).unwrap();
    ws.apply_mark(0, MarkOp::Delete(placed.marks[0].id)).unwrap();
    assert_eq!(ws.image_count(), 1, "history still holds a step that shows the image");
    for i in 0..=crate::edit::HISTORY_LIMIT {
        set(&mut ws, 0, "adsoyad", text(&format!("v{i}"))).unwrap();
    }
    assert_eq!(ws.image_count(), 0, "the steps that held the image are gone, so is the image");
}

#[test]
fn history_steps_share_field_values() {
    let mut ws = forms();
    set(&mut ws, 0, "adsoyad", text("Ali")).unwrap();
    let first = ws.field_value_ptr("adsoyad");
    set(&mut ws, 0, "posta", text("06000")).unwrap();
    assert!(std::sync::Arc::ptr_eq(&first, &ws.field_value_ptr("adsoyad")), "an unchanged value is not copied per step");
}

#[test]
fn has_marks_counts_a_field_value_on_every_page_of_its_name() {
    let mut ws = forms();
    set(&mut ws, 0, "adsoyad", text("x")).unwrap();
    let other: Vec<_> = (0..300).map(|_| ws.list[1]).collect();
    ws.apply(other).unwrap();
    assert!(ws.info().has_marks, "the name also occurs on page 2");
}

/// Dönmüş / kırpılmış sayfalarda alan kutusu, MuPDF'in gerçekte çizdiği alan görünümüyle örtüşmeli.
#[test]
fn field_rects_match_rendered_widgets() {
    let cases = [
        ("/Rotate 90", 4),
        ("/Rotate 90", 20),
        ("/Rotate 180", 4),
        ("/Rotate 180", 20),
        ("/Rotate 270", 20),
        ("/CropBox [50 60 450 700]", 4),
        ("/CropBox [50 60 450 700] /Rotate 270", 20),
        ("/CropBox [50 60 450 700] /Rotate 180", 20),
    ];
    let mut objs = vec![String::new(), String::new(), xobj(40, 20, "0 g 0 0 40 20 re f")];
    let mut kids = Vec::new();
    for (i, (extra, flags)) in cases.iter().enumerate() {
        let (page, widget) = (4 + 2 * i, 5 + 2 * i);
        kids.push(format!("{page} 0 R"));
        objs.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] {extra} /Annots [{widget} 0 R] >>"));
        objs.push(format!(
            "<< /Type /Annot /Subtype /Widget /FT /Btn /Ff 65536 /T (w{i}) /Rect [100 200 140 220] /F {flags} /AP << /N 3 0 R >> /P {page} 0 R >>"
        ));
    }
    let widgets: Vec<_> = (0..cases.len()).map(|i| format!("{} 0 R", 5 + 2 * i)).collect();
    objs[0] = format!("<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [{}] >> >>", widgets.join(" "));
    objs[1] = format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.join(" "), cases.len());
    let (_g, path) = raw_file("rendered", &objs);
    let doc = PdfDocument::open(path.to_str().unwrap()).unwrap();
    let mut ws = Workspace::open(path, None).unwrap();
    for (i, (extra, flags)) in cases.iter().enumerate() {
        let page = doc.load_pdf_page(i as i32).unwrap();
        let bounds = page.bounds().unwrap();
        let pix = page.to_pixmap(&mupdf::Matrix::new_scale(1., 1.), &mupdf::Colorspace::device_rgb(), false, true).unwrap();
        let (w, n) = (pix.width() as usize, pix.n() as usize);
        let dark: Vec<(usize, usize)> = (0..pix.samples().len() / n).map(|p| (p % w, p / w)).filter(|&(x, y)| pix.samples()[(y * w + x) * n] < 128).collect();
        assert!(!dark.is_empty(), "{extra}/{flags}: MuPDF drew nothing");
        let (x0, x1) = (dark.iter().map(|d| d.0).min().unwrap(), dark.iter().map(|d| d.0).max().unwrap());
        let (y0, y1) = (dark.iter().map(|d| d.1).min().unwrap(), dark.iter().map(|d| d.1).max().unwrap());
        let drawn = (
            pix.x() as f32 + x0 as f32 - bounds.x0,
            pix.y() as f32 + y0 as f32 - bounds.y0,
            (x1 - x0 + 1) as f32,
            (y1 - y0 + 1) as f32,
        );
        let got = find(&mut ws, i as u32, &format!("w{i}")).rect;
        let close = |a: f32, b: f32| (a - b).abs() <= 1.5;
        assert!(
            close(got.x, drawn.0) && close(got.y, drawn.1) && close(got.w, drawn.2) && close(got.h, drawn.3),
            "{extra} F={flags}: rect {got:?} vs drawn {drawn:?}"
        );
    }
}

#[test]
fn unison_radio_restored_through_a_sibling_empties_the_snapshot() {
    // 5 ve 6: açık durumu A olan iki kutu (5 seçili); 7: B; hepsi birlikte hareket eder.
    let kid = |on: &str, state: &str, rect: &str| {
        format!("<< /Type /Annot /Subtype /Widget /Parent 8 0 R /Rect [{rect}] /F 4 /AS /{state} /AP << /N << /{on} 4 0 R /Off 4 0 R >> >> >>")
    };
    let parent = format!("<< /FT /Btn /Ff {} /T (g) /V /A /Kids [5 0 R 6 0 R 7 0 R] >>", RADIO | UNISON);
    let objs = vec![
        xobj(10, 10, "0 g"),
        kid("A", "A", "72 700 90 718"),
        kid("A", "Off", "100 700 118 718"),
        kid("B", "Off", "120 700 138 718"),
        parent,
    ];
    let (_g, mut ws) = open_raw("unison", form_doc("", "5 0 R 6 0 R 7 0 R", objs));
    let kids = objs_of(&mut ws, "g");
    ws.set_field(0, kids[2], toggle("B")).unwrap();
    assert!(!ws.field_snapshot_is_empty());
    ws.set_field(0, kids[1], toggle("A")).unwrap();
    assert!(ws.field_snapshot_is_empty(), "the original selection (state A) is restored by another A box");
}

#[test]
fn kids_cycle_among_ancestors_makes_the_widget_unreadable() {
    let (names, skipped, missing) = within_timeout(|| {
        let rest = vec![
            "<< /Type /Annot /Subtype /Widget /FT /Tx /Parent 5 0 R /Rect [72 700 200 720] /F 4 >>".to_string(), // 4
            "<< /T (a) /Kids [4 0 R 6 0 R] >>".to_string(), // 5: geçerli /Parent zinciri, ama 5 -> 6 -> 5 /Kids döngüsü
            "<< /T (b) /Kids [5 0 R] >>".to_string(),       // 6
            tx("ok", "72 600 200 620", ""),                  // 7
        ];
        let (_g, mut ws) = open_raw("kidscycle", form_doc("", "4 0 R 7 0 R", rest));
        let result = ws.fields(0).unwrap();
        let missing = ws.set_field(0, 4, text("x")).unwrap_err() == CoreError::FieldNotFound;
        (result.fields.iter().map(|f| f.name.clone()).collect::<Vec<_>>(), result.skipped, missing)
    });
    assert_eq!(names, ["ok"]);
    assert!(skipped && missing);
}

#[test]
fn text_decoding_uses_pdfdoc_encoding() {
    use crate::fields_read::decode_text;
    assert_eq!(decode_text(&[0x80, 0x41, 0xA0, 0x18, 0xE9]), "\u{2022}A\u{20AC}\u{2D8}\u{E9}");
    assert_eq!(decode_text(&[0xFE, 0xFF, 0x00, 0x41]), "A");
    assert_eq!(decode_text(&[0xEF, 0xBB, 0xBF, 0x42]), "B");
}

#[test]
fn apless_radio_uses_opt_kid_order() {
    let kid = |rect: &str| format!("<< /Type /Annot /Subtype /Widget /Parent 6 0 R /Rect [{rect}] /F 4 >>");
    let parent = |opt: &str| format!("<< /FT /Btn /Ff {RADIO} /T (r) /Kids [4 0 R 5 0 R] {opt} >>");
    let objs = |opt: &str| form_doc("", "4 0 R 5 0 R", vec![kid("72 700 90 718"), kid("100 700 118 718"), parent(opt)]);
    let (_g, mut ws) = open_raw("optorder", objs("/Opt [(K) (E)]"));
    let fields = ws.fields(0).unwrap().fields;
    let ons: Vec<_> = fields.iter().map(|f| if let FieldKind::Radio { on, .. } = &f.kind { on.clone() } else { String::new() }).collect();
    assert_eq!(ons, ["K", "E"]);
    ws.set_field(0, fields[1].obj, toggle("E")).unwrap();
    assert_eq!(picks(&mut ws, "r"), [false, true]);
    // /Opt yok: açık durum bilinmez, alanlar okunamaz sayılır.
    let (_h, mut ws) = open_raw("noopt", objs(""));
    let result = ws.fields(0).unwrap();
    assert!(result.fields.is_empty() && result.skipped);
}

#[test]
fn single_select_list_accepts_one_value_only() {
    let list = "<< /Type /Annot /Subtype /Widget /FT /Ch /T (l) /Rect [72 700 200 760] /F 4 /Opt [(a) (b)] >>".to_string();
    let (_g, mut ws) = open_raw("single", form_doc("", "4 0 R", vec![list]));
    set(&mut ws, 0, "l", choice(&["a"])).unwrap();
    assert_eq!(find(&mut ws, 0, "l").value, choice(&["a"]));
    assert_eq!(set(&mut ws, 0, "l", choice(&["a", "b"])).unwrap_err(), CoreError::InvalidField);
}

#[test]
fn page_key_generation_is_linear_in_the_page_count() {
    let mut ws = forms();
    let first = ws.list[0];
    let started = std::time::Instant::now();
    ws.apply(vec![first; 20_000]).unwrap();
    let keys = ws.info().keys;
    assert_eq!(keys.len(), 20_000);
    assert_ne!(keys[0], keys[1]);
    assert_eq!(keys[1], keys[19_999], "all later copies share the read-only key");
    assert!(started.elapsed() < Duration::from_secs(3), "quadratic key generation: {:?}", started.elapsed());
}

#[test]
fn page_tracking_uses_the_kind_of_the_field() {
    let page = |annot: &str| format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Annots [{annot}] >>");
    let objs = vec![
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R 5 0 R] /DA (/Helv 0 Tf 0 g) >> >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R 6 0 R] /Count 2 >>".to_string(),
        page("4 0 R"),
        tx("d", "72 700 200 720", ""),
        "<< /Type /Annot /Subtype /Widget /FT /Btn /T (d) /Rect [72 650 90 668] /F 4 >>".to_string(),
        page("5 0 R"),
    ];
    let (_g, mut ws) = open_raw("pagekinds", objs);
    let before = ws.info().keys;
    let obj = find(&mut ws, 0, "d").obj;
    let after = ws.set_field(0, obj, text("x")).unwrap().info;
    assert_ne!(after.keys[0], before[0]);
    assert_eq!(after.keys[1], before[1], "the same-name checkbox page is not touched by a text edit");
    // Düzenlenen sayfa silinince geriye değişmemiş onay kutusu sayfası kalır.
    let kept = ws.list[1];
    assert!(!ws.apply(vec![kept]).unwrap().has_marks);
}

#[test]
fn kids_walk_checks_depth_before_the_cache() {
    let (names, skipped) = within_timeout(|| {
        // 4: önce okunup önbelleğe giren alan; 5: çalışan; 6..=38: 33 halkalık /Kids zinciri, sonuncusu 4'ü gösterir (derinlik 33).
        let mut rest = vec![
            tx("d", "72 700 200 720", ""),
            "<< /Type /Annot /Subtype /Widget /FT /Tx /Parent 6 0 R /Rect [72 600 200 620] /F 4 >>".to_string(),
        ];
        for k in 6..=38 {
            let kid = if k < 38 { k + 1 } else { 4 };
            let name = if k == 6 { "/T (c) " } else { "" };
            rest.push(format!("<< {name}/Kids [{kid} 0 R] >>"));
        }
        let (_g, mut ws) = open_raw("deepcache", form_doc("", "4 0 R 5 0 R", rest));
        let result = ws.fields(0).unwrap();
        (result.fields.iter().map(|f| f.name.clone()).collect::<Vec<_>>(), result.skipped)
    });
    assert_eq!(names, ["d"]);
    assert!(skipped);
}

#[test]
fn cached_subtree_counts_toward_the_depth_limit() {
    let (names, skipped) = within_timeout(|| {
        // 4: çocuğu (38) olan alan, önce okunup yüksekliği 1 olarak önbelleğe girer; 6..=37: 32 halkalık zincir 4'ü derinlik 32'de gösterir, çocuğu 33'e düşer.
        let mut rest = vec![
            "<< /T (d) /FT /Tx /Kids [38 0 R] >>".to_string(),
            "<< /Type /Annot /Subtype /Widget /FT /Tx /Parent 6 0 R /Rect [72 600 200 620] /F 4 >>".to_string(),
        ];
        for k in 6..=37 {
            let kid = if k < 37 { k + 1 } else { 4 };
            let name = if k == 6 { "/T (c) " } else { "" };
            rest.push(format!("<< {name}/Kids [{kid} 0 R] >>"));
        }
        rest.push("<< /Type /Annot /Subtype /Widget /Parent 4 0 R /Rect [72 700 200 720] /F 4 >>".to_string());
        let (_g, mut ws) = open_raw("deepsubtree", form_doc("", "38 0 R 5 0 R", rest));
        let result = ws.fields(0).unwrap();
        (result.fields.iter().map(|f| f.name.clone()).collect::<Vec<_>>(), result.skipped)
    });
    assert_eq!(names, ["d"]);
    assert!(skipped);
}

#[test]
fn empty_export_value_is_an_explicit_choice() {
    let combo = "<< /Type /Annot /Subtype /Widget /FT /Ch /Ff 131072 /T (c) /Rect [72 700 200 720] /F 4 /Opt [[() (None)] (Yes)] /V () >>".to_string();
    let (_g, mut ws) = open_raw("emptychoice", form_doc("", "4 0 R", vec![combo]));
    assert_eq!(find(&mut ws, 0, "c").value, choice(&[""]));
}
