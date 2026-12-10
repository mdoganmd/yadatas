//! Form değerlerini dosyaya yazma, kayıt denetimi ve sabitleyerek kaydetme testleri (Task 5).
use crate::fields::{FieldKind, FieldValue, FieldView};
use crate::produce::{Hooks, OutlinePolicy, WriteRequest};
use crate::workspace::{SaveTarget, Workspace};
use crate::CoreError;
use mupdf::pdf::{PdfDocument, PdfObject};
use mupdf::TextPageFlags;
use std::path::{Path, PathBuf};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures").join(name)
}

struct Temp(PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp(tag: &str) -> Temp {
    let dir = std::env::temp_dir().join(format!("pdf-fsave-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    Temp(dir)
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

fn find(ws: &mut Workspace, page: u32, name: &str) -> FieldView {
    ws.fields(page).unwrap().fields.into_iter().find(|f| f.name == name).unwrap_or_else(|| panic!("no field {name}"))
}

fn set(ws: &mut Workspace, page: u32, name: &str, value: FieldValue) {
    let obj = find(ws, page, name).obj;
    ws.set_field(page, obj, value).unwrap();
}

fn save_as(ws: &mut Workspace, path: &Path) -> Result<crate::workspace::SaveOutcome, CoreError> {
    ws.save(SaveTarget::As(path.to_path_buf()), u64::MAX, &Hooks::default(), false, Default::default())
}

fn open_pw(path: &Path, pw: Option<&str>) -> PdfDocument {
    let mut d = PdfDocument::open(path.to_str().unwrap()).unwrap();
    if d.needs_password().unwrap() {
        assert!(d.authenticate(pw.expect("password needed")).unwrap());
    }
    d
}

/// Sayfa metni; `annots`: alan görünümleri dahil.
fn page_text(path: &Path, pw: Option<&str>, page: i32, annots: bool) -> String {
    let d = open_pw(path, pw);
    d.load_page(page).unwrap().to_display_list(annots).unwrap().to_text_page(TextPageFlags::empty()).unwrap().to_text().unwrap()
}

/// Sayfadaki alan kutuları: (tam ad, kutu nesnesi).
fn widgets(doc: &PdfDocument, page: i32) -> Vec<(String, PdfObject)> {
    let annots = doc.find_page(page).unwrap().get_dict("Annots").unwrap().unwrap();
    annots
        .array_iter()
        .unwrap()
        .filter_map(Result::ok)
        .filter(|a| a.get_dict("Subtype").unwrap().is_some_and(|s| s.as_name().unwrap() == b"Widget"))
        .filter_map(|a| crate::fields_write::full_name(&a).unwrap().map(|n| (n, a)))
        .collect()
}

/// "Bayt bayt aynı" tanımı: sözlük `/Filter`, `/DecodeParms`, `/Length` dışında aynı (anahtarlar ve değerler, başvurular çözülmüş) ve
/// çözülmüş akış baytları aynı. Tam dosya yazıcısı dokunulmamış sıkıştırılmamış akışları da sıkıştırır (1A'dan beri her akış için böyle).
/// Nesnenin başvuruları çözülmüş, numaralardan bağımsız dökümü (akış baytları dahil; `/Length`, `/Filter` hariç: yeniden
/// sıkıştırma baytı değil içeriği değiştirir). Üst düğüm ve sayfa başvuruları atlanır; döngüler ilk görülme sırasıyla işaretlenir.
fn deep(obj: &PdfObject, seen: &mut Vec<i32>, depth: u8) -> String {
    let resolved;
    let mut shown = obj;
    if obj.is_indirect().unwrap() {
        let x = obj.as_indirect().unwrap();
        if let Some(i) = seen.iter().position(|&y| y == x) {
            return format!("#{i}");
        }
        seen.push(x);
        resolved = obj.resolve().unwrap().expect("dangling reference");
        shown = &resolved;
    }
    if depth == 0 {
        return "..".into();
    }
    if shown.is_dict().unwrap() {
        let mut parts: Vec<String> = shown
            .dict_iter()
            .unwrap()
            .filter_map(Result::ok)
            .map(|(k, v)| (String::from_utf8_lossy(&k.as_name().unwrap()).into_owned(), v))
            .filter(|(k, _)| !matches!(k.as_str(), "Parent" | "P" | "Length" | "Filter" | "DecodeParms"))
            .map(|(k, v)| format!("/{k}={}", deep(&v, seen, depth - 1)))
            .collect();
        parts.sort();
        if shown.is_stream().unwrap() {
            parts.push(format!("stream{:?}", shown.read_stream().unwrap()));
        }
        return format!("<<{}>>", parts.join(""));
    }
    if shown.is_array().unwrap() {
        let parts: Vec<String> = shown.array_iter().unwrap().filter_map(Result::ok).map(|v| deep(&v, seen, depth - 1)).collect();
        return format!("[{}]", parts.join(" "));
    }
    shown.to_string()
}

/// Kutunun gerçek içeriği: sözlük, görünüm akışları (onay kutusu ve seçenek düğmesi durumları dahil), yazı tipi dosyaları.
fn fingerprint(widget: &PdfObject) -> String {
    deep(widget, &mut Vec::new(), 12)
}

fn widget_of(doc: &PdfDocument, page: i32, name: &str) -> PdfObject {
    widgets(doc, page).into_iter().find(|(n, _)| n == name).unwrap_or_else(|| panic!("no widget {name}")).1
}

/// Yaz → kaydet (Farklı kaydet) → yeniden aç → alanın değeri aynı.
fn roundtrip(tag: &str, name: &str, value: FieldValue) {
    let t = temp(tag);
    let mut ws = Workspace::open(fixture("forms.pdf"), None).unwrap();
    set(&mut ws, 0, name, value.clone());
    let out = t.0.join("cikti.pdf");
    save_as(&mut ws, &out).unwrap();
    let mut reopened = Workspace::open(out, None).unwrap();
    let got = find(&mut reopened, 0, name).value;
    assert_eq!(got, value, "{name} after reopen");
}

#[test]
fn roundtrip_text() {
    roundtrip("text", "adsoyad", text("Ayşe Yılmaz"));
}

#[test]
fn roundtrip_multiline() {
    roundtrip("multi", "aciklama", text("birinci satır\nikinci satır"));
}

#[test]
fn roundtrip_comb() {
    roundtrip("comb", "tckn", text("12345678901"));
}

#[test]
fn roundtrip_checkbox() {
    roundtrip("check", "kabul", toggle("Yes"));
}

#[test]
fn roundtrip_radio() {
    let t = temp("radio");
    let mut ws = Workspace::open(fixture("forms.pdf"), None).unwrap();
    let kids: Vec<_> = ws.fields(0).unwrap().fields.into_iter().filter(|f| f.name == "cinsiyet").collect();
    ws.set_field(0, kids[1].obj, toggle("E")).unwrap();
    let out = t.0.join("cikti.pdf");
    save_as(&mut ws, &out).unwrap();
    let mut reopened = Workspace::open(out.clone(), None).unwrap();
    let picked: Vec<bool> = reopened
        .fields(0)
        .unwrap()
        .fields
        .iter()
        .filter(|f| f.name == "cinsiyet")
        .map(|f| {
            let FieldKind::Radio { on, .. } = &f.kind else { panic!() };
            f.value == toggle(on)
        })
        .collect();
    assert_eq!(picked, [false, true]);
    // Dosyada: grup `/V` ad olarak, kardeşlerin `/AS`'i (açık durum adı ya da `Off`).
    let doc = open_pw(&out, None);
    let states: Vec<String> = widgets(&doc, 0)
        .into_iter()
        .filter(|(n, _)| n == "cinsiyet")
        .map(|(_, w)| String::from_utf8(w.get_dict("AS").unwrap().unwrap().as_name().unwrap()).unwrap())
        .collect();
    assert_eq!(states, ["Off", "E"]);
    let group = widget_of(&doc, 0, "cinsiyet").get_dict("Parent").unwrap().unwrap();
    assert!(group.get_dict("V").unwrap().unwrap().is_name().unwrap());
}

#[test]
fn roundtrip_combo() {
    roundtrip("combo", "il", choice(&["Ankara"]));
}

#[test]
fn roundtrip_combo_editable() {
    roundtrip("comboe", "ilce", choice(&["Çankaya"]));
}

#[test]
fn roundtrip_list_multi() {
    let t = temp("list");
    let mut ws = Workspace::open(fixture("forms.pdf"), None).unwrap();
    let FieldKind::List { options, .. } = find(&mut ws, 0, "diller").kind else { panic!("diller is a list") };
    assert!(options.len() >= 3);
    // Seçenek sırasının tersiyle verilse de `/V` dizi ve `/I` sıralı yazılır.
    let want = vec![options[2].export.clone(), options[0].export.clone()];
    set(&mut ws, 0, "diller", FieldValue::Choice(want));
    let out = t.0.join("cikti.pdf");
    save_as(&mut ws, &out).unwrap();
    let doc = open_pw(&out, None);
    let field = widget_of(&doc, 0, "diller");
    let field = crate::fields_write::terminal_parent(&field).unwrap().unwrap_or(field);
    let v = field.get_dict("V").unwrap().unwrap();
    assert!(v.is_array().unwrap() && v.len().unwrap() == 2);
    let i: Vec<i32> = field.get_dict("I").unwrap().unwrap().array_iter().unwrap().map(|x| x.unwrap().as_int().unwrap()).collect();
    assert_eq!(i, [0, 2]);
    let mut reopened = Workspace::open(out, None).unwrap();
    assert_eq!(find(&mut reopened, 0, "diller").value, FieldValue::Choice(vec![options[0].export.clone(), options[2].export.clone()]));
}

#[test]
fn text_field_turkish_glyphs() {
    let t = temp("tr");
    let mut ws = Workspace::open(fixture("forms.pdf"), None).unwrap();
    set(&mut ws, 0, "adsoyad", text("ğüşıöç İ"));
    let out = t.0.join("cikti.pdf");
    save_as(&mut ws, &out).unwrap();
    // Alanın görünümü yedek yazı tipiyle çizilir; harf kaybolmaz.
    let got = page_text(&out, None, 0, true);
    assert!(got.contains("ğüşıöç İ"), "extracted: {got:?}");
    // Görünümsüz metin (sayfanın kendisi) değişmez.
    assert!(!page_text(&out, None, 0, false).contains("ğüşıöç"));
}

#[test]
fn untouched_fields_bytes_preserved() {
    let t = temp("bytes");
    let mut ws = Workspace::open(fixture("forms.pdf"), None).unwrap();
    set(&mut ws, 0, "adsoyad", text("Ali"));
    let out = t.0.join("cikti.pdf");
    save_as(&mut ws, &out).unwrap();
    let (src, dst) = (open_pw(&fixture("forms.pdf"), None), open_pw(&out, None));
    for name in ["aciklama", "tckn", "posta", "kabul", "cinsiyet", "il", "ilce", "diller", "basvuruno", "gonder", "imza"] {
        assert_eq!(fingerprint(&widget_of(&src, 0, name)), fingerprint(&widget_of(&dst, 0, name)), "{name} must not change");
    }
    assert_ne!(fingerprint(&widget_of(&src, 0, "adsoyad")), fingerprint(&widget_of(&dst, 0, "adsoyad")));
}

#[test]
fn signature_field_untouched() {
    let t = temp("sig");
    // Başka alan yokken: imza alanı (ve imza sözlüğü) kayıttan sonra da aynı.
    let mut ws = Workspace::open(fixture("signed.pdf"), None).unwrap();
    let out = t.0.join("cikti.pdf");
    save_as(&mut ws, &out).unwrap();
    let sig = |doc: &PdfDocument| {
        let (_, w) = widgets(doc, 0).into_iter().next().expect("signature widget");
        (fingerprint(&w), w.get_dict("V").unwrap().map(|v| deep(&v, &mut Vec::new(), 12)))
    };
    assert_eq!(sig(&open_pw(&fixture("signed.pdf"), None)), sig(&open_pw(&out, None)));
    // Başka bir alanın değeri yazılırken (değer yazma yolu gerçekten çalışır) imza alanı bayt bayt aynı kalır.
    let mut ws = Workspace::open(fixture("forms.pdf"), None).unwrap();
    set(&mut ws, 0, "posta", text("06000"));
    let out = t.0.join("forms.pdf");
    save_as(&mut ws, &out).unwrap();
    assert_eq!(Workspace::open(out.clone(), None).unwrap().fields(0).unwrap().fields.iter().find(|f| f.name == "posta").unwrap().value, text("06000"));
    assert_eq!(fingerprint(&widget_of(&open_pw(&fixture("forms.pdf"), None), 0, "imza")), fingerprint(&widget_of(&open_pw(&out, None), 0, "imza")));
}

fn broken_survives(tag: &str, need_appearances: bool) {
    let t = temp(tag);
    let input = t.0.join("girdi.pdf");
    {
        let doc = PdfDocument::open(fixture("forms_broken.pdf").to_str().unwrap()).unwrap();
        if need_appearances {
            let mut form = doc.catalog().unwrap().get_dict("AcroForm").unwrap().unwrap();
            form.dict_put("NeedAppearances", PdfObject::new_bool(true)).unwrap();
        }
        doc.save(input.to_str().unwrap()).unwrap();
    }
    let mut ws = Workspace::open(input.clone(), None).unwrap();
    let page = ws.fields(0).unwrap();
    assert!(page.skipped, "the fixture has an unreadable field");
    let good = page.fields.iter().find(|f| matches!(f.kind, FieldKind::Text { .. }) && !f.readonly).expect("a readable text field").clone();
    let before: Vec<_> = widgets_all(&open_pw(&input, None), 0).into_iter().filter(|(n, _)| *n != good.name).map(|(n, w)| (n, fingerprint(&w))).collect();
    ws.set_field(0, good.obj, text("deneme")).unwrap();
    let out = t.0.join("cikti.pdf");
    save_as(&mut ws, &out).unwrap();
    let doc = open_pw(&out, None);
    let after: Vec<_> = widgets_all(&doc, 0).into_iter().filter(|(n, _)| *n != good.name).map(|(n, w)| (n, fingerprint(&w))).collect();
    assert_eq!(before, after, "unreadable and untouched fields stay byte for byte as they were");
    let flag = doc.catalog().unwrap().get_dict("AcroForm").unwrap().unwrap().get_dict("NeedAppearances").unwrap().map(|v| v.as_bool().unwrap());
    let before_flag = open_pw(&input, None).catalog().unwrap().get_dict("AcroForm").unwrap().unwrap().get_dict("NeedAppearances").unwrap().map(|v| v.as_bool().unwrap());
    assert_eq!(flag, before_flag, "the flag is left as it was");
    let mut reopened = Workspace::open(out, None).unwrap();
    assert_eq!(find(&mut reopened, 0, &good.name).value, text("deneme"));
}

#[test]
fn broken_field_survives_save() {
    broken_survives("broken", false);
}

#[test]
fn broken_field_survives_save_with_need_appearances() {
    broken_survives("brokenna", true);
}

/// Adı çözülemeyenler dahil bütün kutular (ad yoksa `?<sıra>`).
fn widgets_all(doc: &PdfDocument, page: i32) -> Vec<(String, PdfObject)> {
    let annots = doc.find_page(page).unwrap().get_dict("Annots").unwrap().unwrap();
    annots
        .array_iter()
        .unwrap()
        .filter_map(Result::ok)
        .enumerate()
        .filter(|(_, a)| a.get_dict("Subtype").unwrap().is_some_and(|s| s.as_name().unwrap() == b"Widget"))
        .map(|(i, a)| (crate::fields_write::full_name(&a).ok().flatten().unwrap_or_else(|| format!("?{i}")), a))
        .collect()
}

#[test]
fn same_name_value_written_once_on_both_pages() {
    let t = temp("same");
    let mut ws = Workspace::open(fixture("forms.pdf"), None).unwrap();
    set(&mut ws, 1, "adsoyad", text("Veli Demir"));
    let out = t.0.join("cikti.pdf");
    save_as(&mut ws, &out).unwrap();
    let doc = open_pw(&out, None);
    let (first, second) = (widget_of(&doc, 0, "adsoyad"), widget_of(&doc, 1, "adsoyad"));
    // İki kutu tek alan düğümünü paylaşır; `/V` orada tek kez durur, kutularda değil.
    let node = |w: &PdfObject| crate::fields_write::terminal_parent(w).unwrap();
    match (node(&first), node(&second)) {
        (Some(a), Some(b)) => {
            assert_eq!(a.as_indirect().unwrap(), b.as_indirect().unwrap(), "one shared field node");
            assert!(first.get_dict("V").unwrap().is_none() && second.get_dict("V").unwrap().is_none());
            assert!(a.get_dict("V").unwrap().is_some());
        }
        _ => {
            // Ayrı alan düğümleri aynı adı taşıyorsa ikisinin değeri de yazılır.
            assert!(first.get_dict("V").unwrap().is_some() && second.get_dict("V").unwrap().is_some());
        }
    }
    for page in 0..2 {
        assert!(page_text(&out, None, page, true).contains("Veli Demir"), "page {page} shows the value");
    }
    let mut reopened = Workspace::open(out, None).unwrap();
    assert_eq!(find(&mut reopened, 0, "adsoyad").value, text("Veli Demir"));
    assert_eq!(find(&mut reopened, 1, "adsoyad").value, text("Veli Demir"));
}

#[test]
fn encrypted_form_keeps_password_and_values() {
    let t = temp("enc");
    let mut ws = Workspace::open(fixture("forms_encrypted.pdf"), Some("test123".into())).unwrap();
    let source_perms = open_pw(&fixture("forms_encrypted.pdf"), Some("test123")).permissions().bits();
    set(&mut ws, 0, "adsoyad", text("Gizli Ad"));
    let out = t.0.join("cikti.pdf");
    save_as(&mut ws, &out).unwrap();
    assert_eq!(Workspace::open(out.clone(), None).err(), Some(CoreError::NeedsPassword));
    assert_eq!(Workspace::open(out.clone(), Some("yanlis".into())).err(), Some(CoreError::WrongPassword));
    let doc = open_pw(&out, Some("test123"));
    assert_eq!(doc.permissions().bits(), source_perms);
    let mut reopened = Workspace::open(out, Some("test123".into())).unwrap();
    assert_eq!(find(&mut reopened, 0, "adsoyad").value, text("Gizli Ad"));
}

#[test]
fn extract_and_split_include_unsaved_values() {
    let t = temp("extract");
    let mut ws = Workspace::open(fixture("forms.pdf"), None).unwrap();
    set(&mut ws, 0, "adsoyad", text("Ali"));
    let pages = ws.list()[..1].to_vec();
    let (path, _) = ws.extract(pages, &t.0, "parca").unwrap();
    let mut part = Workspace::open(path, None).unwrap();
    assert_eq!(find(&mut part, 0, "adsoyad").value, text("Ali"));
    let report = ws.split(vec![vec![0], vec![1]], &t.0, "bol", None);
    assert!(report.failed.is_none(), "{:?}", report.failed);
    assert_eq!(report.written.len(), 2);
    for path in report.written {
        let mut part = Workspace::open(path, None).unwrap();
        assert_eq!(find(&mut part, 0, "adsoyad").value, text("Ali"), "every part carries the value");
    }
    // Ayır/Böl çalışma alanını değiştirmez: değer hâlâ bekliyor.
    assert!(!ws.field_snapshot_is_empty());
}

#[test]
fn deleted_page_field_pruned_and_others_kept() {
    let t = temp("prune");
    let mut ws = Workspace::open(fixture("forms.pdf"), None).unwrap();
    set(&mut ws, 0, "adsoyad", text("Ali"));
    let kept = ws.list()[..1].to_vec();
    ws.apply(kept).unwrap();
    let out = t.0.join("cikti.pdf");
    save_as(&mut ws, &out).unwrap();
    let doc = open_pw(&out, None);
    assert_eq!(doc.page_count().unwrap(), 1);
    let on_page = widgets_all(&doc, 0).len();
    let mut all = 0;
    for x in 1..doc.xref_len().unwrap() as i32 {
        if doc.xref_object(x).ok().flatten().is_some_and(|o| o.get_dict("Subtype").ok().flatten().is_some_and(|s| s.as_name().is_ok_and(|n| n == b"Widget"))) {
            all += 1;
        }
    }
    assert_eq!(all, on_page, "no widget of the deleted page survives");
    let mut reopened = Workspace::open(out, None).unwrap();
    assert_eq!(find(&mut reopened, 0, "adsoyad").value, text("Ali"));
    assert_eq!(find(&mut reopened, 0, "posta").value, text(""));
}

#[test]
fn verify_catches_wrong_field_value() {
    let t = temp("verify");
    let target = t.0.join("hedef.pdf");
    std::fs::copy(fixture("forms.pdf"), &target).unwrap();
    let before = std::fs::read(&target).unwrap();
    let mut ws = Workspace::open(target.clone(), None).unwrap();
    set(&mut ws, 0, "adsoyad", text("Ali"));
    let hooks = Hooks { corrupt_field: true, ..Default::default() };
    assert_eq!(ws.save(SaveTarget::Overwrite, u64::MAX, &hooks, false, Default::default()).unwrap_err(), CoreError::FormVerifyFailed);
    assert_eq!(std::fs::read(&target).unwrap(), before, "target is untouched");
    assert!(!ws.field_snapshot_is_empty(), "the value is still pending");
    assert!(ws.info().has_marks && ws.info().can_undo);
    let tmps = std::fs::read_dir(&t.0).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().ends_with(".tmp")).count();
    assert_eq!(tmps, 0);
    // Kanca yokken aynı kayıt başarılı.
    ws.save(SaveTarget::Overwrite, u64::MAX, &Hooks::default(), false, Default::default()).unwrap();
}

fn flat(ws: &mut Workspace, out: &Path) -> Result<Vec<crate::WriteWarning>, CoreError> {
    ws.save_flattened(out.to_path_buf(), false)
}

#[test]
fn flatten_leaves_no_fields() {
    let t = temp("flat");
    let mut ws = Workspace::open(fixture("forms.pdf"), None).unwrap();
    set(&mut ws, 0, "adsoyad", text("Ali"));
    set(&mut ws, 0, "kabul", toggle("Yes"));
    let out = t.0.join("sabit.pdf");
    flat(&mut ws, &out).unwrap();
    let doc = open_pw(&out, None);
    for page in 0..doc.page_count().unwrap() {
        let annots = doc.find_page(page).unwrap().get_dict("Annots").unwrap();
        for a in annots.into_iter().flat_map(|a| a.array_iter().unwrap().filter_map(Result::ok).collect::<Vec<_>>()) {
            assert!(!a.get_dict("Subtype").unwrap().is_some_and(|s| s.as_name().unwrap() == b"Widget"), "no widget on page {page}");
        }
    }
    assert!(!doc.has_acro_form().unwrap());
    assert!(!Workspace::open(out, None).unwrap().form_info().has_fields);
}

#[test]
fn flatten_keeps_values_visible_and_page_count() {
    let t = temp("flatvis");
    let mut ws = Workspace::open(fixture("forms.pdf"), None).unwrap();
    set(&mut ws, 0, "adsoyad", text("Ayşe Demir"));
    let out = t.0.join("sabit.pdf");
    flat(&mut ws, &out).unwrap();
    let doc = open_pw(&out, None);
    assert_eq!(doc.page_count().unwrap(), 2);
    // Değer artık sayfa içeriğinde: açıklamasız metin çıkarmada da var; ikinci sayfadaki aynı adlı alanda da.
    for page in 0..2 {
        assert!(page_text(&out, None, page, false).contains("Ayşe Demir"), "page {page}");
    }
}

#[test]
fn flatten_rejects_current_file() {
    let t = temp("flatsame");
    let target = t.0.join("belge.pdf");
    std::fs::copy(fixture("forms.pdf"), &target).unwrap();
    let before = std::fs::read(&target).unwrap();
    let mut ws = Workspace::open(target.clone(), None).unwrap();
    set(&mut ws, 0, "adsoyad", text("Ali"));
    assert_eq!(flat(&mut ws, &target).unwrap_err(), CoreError::FlattenSameFile);
    // Aynı dosyanın başka yazılışı da reddedilir.
    let alias = t.0.join(".").join("belge.pdf");
    assert_eq!(flat(&mut ws, &alias).unwrap_err(), CoreError::FlattenSameFile);
    assert_eq!(std::fs::read(&target).unwrap(), before);
}

#[test]
fn flatten_keeps_workspace_dirty_and_history() {
    let t = temp("flatdirty");
    let source = t.0.join("belge.pdf");
    std::fs::copy(fixture("forms.pdf"), &source).unwrap();
    let mut ws = Workspace::open(source.clone(), None).unwrap();
    set(&mut ws, 0, "adsoyad", text("Ali"));
    let (info, path, sources) = (ws.info(), ws.path().to_path_buf(), ws.sources.len());
    let out = t.0.join("sabit.pdf");
    flat(&mut ws, &out).unwrap();
    assert!(out.is_file());
    assert_eq!(format!("{:?}", (ws.info(), ws.path().to_path_buf(), ws.sources.len())), format!("{:?}", (info, path, sources)));
    assert!(ws.info().has_marks && ws.info().can_undo, "tab stays dirty with its history");
    assert!(!ws.field_snapshot_is_empty());
    assert_eq!(find(&mut ws, 0, "adsoyad").value, text("Ali"));
    // Geri alma hâlâ çalışır; özgün dosya değişmedi.
    ws.undo().unwrap();
    assert_eq!(find(&mut ws, 0, "adsoyad").value, text(""));
    assert_eq!(std::fs::read(&source).unwrap(), std::fs::read(fixture("forms.pdf")).unwrap());
}

#[test]
fn flatten_encrypted_keeps_password() {
    let t = temp("flatenc");
    let mut ws = Workspace::open(fixture("forms_encrypted.pdf"), Some("test123".into())).unwrap();
    let perms = open_pw(&fixture("forms_encrypted.pdf"), Some("test123")).permissions().bits();
    set(&mut ws, 0, "adsoyad", text("Gizli"));
    let out = t.0.join("sabit.pdf");
    flat(&mut ws, &out).unwrap();
    assert_eq!(Workspace::open(out.clone(), None).err(), Some(CoreError::NeedsPassword));
    let doc = open_pw(&out, Some("test123"));
    assert_eq!(doc.permissions().bits(), perms);
    assert!(page_text(&out, Some("test123"), 0, false).contains("Gizli"));
}

#[test]
fn save_clears_pending_fields() {
    let t = temp("clear");
    let mut ws = Workspace::open(fixture("forms.pdf"), None).unwrap();
    set(&mut ws, 0, "adsoyad", text("Ali"));
    assert!(ws.info().has_marks);
    let out = t.0.join("cikti.pdf");
    let outcome = save_as(&mut ws, &out).unwrap();
    assert!(ws.field_snapshot_is_empty());
    assert!(!outcome.info.has_marks, "saved: nothing pending");
    // Yeni kaynak değeri dosyadan okur; geri alma eski kaynağa döner.
    assert_eq!(find(&mut ws, 0, "adsoyad").value, text("Ali"));
    // Üzerine yazarak kaydetme de bekleyen değerleri boşaltır.
    drop(ws);
    let mut ws = Workspace::open(out.clone(), None).unwrap();
    set(&mut ws, 0, "posta", text("06000"));
    ws.save(SaveTarget::Overwrite, u64::MAX, &Hooks::default(), false, Default::default()).unwrap();
    assert!(ws.field_snapshot_is_empty());
    assert_eq!(find(&mut ws, 0, "posta").value, text("06000"));
    assert_eq!(find(&mut ws, 0, "adsoyad").value, text("Ali"));
}

fn request(ws: &Workspace, target: &Path, fields: bool) -> WriteRequest {
    WriteRequest {
        merge: false,
        options: Default::default(),
        pages: ws.list().to_vec(),
        target: target.to_path_buf(),
        keep_encryption: true,
        outline: OutlinePolicy::Remap,
        allow_replace: true,
        marks: None,
        fields: if fields { ws.pending_fields() } else { None },
        flatten: false,
        redactions: None,
        clean_metadata: false,
        page_info: None,
    }
}

#[test]
fn write_reconciles_the_field_snapshot() {
    let t = temp("reconcile");
    let source = t.0.join("belge.pdf");
    std::fs::copy(fixture("forms.pdf"), &source).unwrap();
    let mut ws = Workspace::open(source.clone(), None).unwrap();
    set(&mut ws, 0, "adsoyad", text("Ali"));
    // Başka dosyaya yazım (alanlar verilmedi): değerler bekler.
    ws.write(request(&ws, &t.0.join("baska.pdf"), false)).unwrap();
    assert!(!ws.field_snapshot_is_empty());
    // Geçerli dosyanın üzerine yazım bekleyen değerlerin hepsini yazmalı; yoksa hiçbir şey yazılmadan reddedilir.
    let before = std::fs::read(&source).unwrap();
    assert_eq!(ws.write(request(&ws, &source, false)).unwrap_err(), CoreError::InvalidField);
    assert_eq!(std::fs::read(&source).unwrap(), before, "nothing was written");
    assert!(!ws.field_snapshot_is_empty());
    // Bekleyenin tamamıyla yazım: değer dosyaya girdi, bekleyen kalmadı.
    ws.write(request(&ws, &source, true)).unwrap();
    assert!(ws.field_snapshot_is_empty());
    assert_eq!(find(&mut ws, 0, "adsoyad").value, text("Ali"));
    // Bekleyen kalmadıysa alansız yazım da geçerli.
    ws.write(request(&ws, &source, false)).unwrap();
    let reopened = Workspace::open(source, None).unwrap();
    assert!(!reopened.info().has_marks);
}

#[test]
fn own_fonts_stay_byte_identical() {
    let t = temp("fonts");
    let mut ws = Workspace::open(fixture("forms.pdf"), None).unwrap();
    // Türkçe harfli değer: bizim yazı tipimiz de eklenir ve alt kümeye iner.
    set(&mut ws, 0, "adsoyad", text("ğüşıöç İ"));
    let out = t.0.join("cikti.pdf");
    save_as(&mut ws, &out).unwrap();
    // Her yazı tipi dosyasının (FontFile/2/3) çözülmüş baytları.
    let font_files = |path: &Path| -> Vec<Vec<u8>> {
        let doc = open_pw(path, None);
        let mut out = Vec::new();
        for x in 1..doc.xref_len().unwrap() as i32 {
            let Some(desc) = doc.xref_object(x).unwrap().and_then(|o| o.get_dict("FontFile2").ok().flatten().or_else(|| o.get_dict("FontFile").ok().flatten()).or_else(|| o.get_dict("FontFile3").ok().flatten())) else { continue };
            out.push(desc.read_stream().unwrap());
        }
        out
    };
    let (before, after) = (font_files(&fixture("forms.pdf")), font_files(&out));
    assert!(!before.is_empty(), "the fixture embeds a font");
    for file in &before {
        assert!(after.contains(file), "the document's own font file is kept byte for byte");
    }
    // Bizim eklediğimiz yazı tipi alt kümeye iner (tam Arial birkaç yüz KB); alt kümeleme kalkarsa bu denetim düşer.
    let added: Vec<_> = after.iter().filter(|f| !before.contains(f)).collect();
    assert!(!added.is_empty(), "our own font was added next to it");
    assert!(added.iter().all(|f| f.len() < 100_000), "added font is subset: {:?}", added.iter().map(|f| f.len()).collect::<Vec<_>>());
}

#[test]
fn need_appearances_stays_and_only_changed_fields_are_written() {
    let t = temp("need");
    let flagged = t.0.join("bayrakli.pdf");
    {
        let doc = PdfDocument::open(fixture("forms.pdf").to_str().unwrap()).unwrap();
        let mut form = doc.catalog().unwrap().get_dict("AcroForm").unwrap().unwrap();
        form.dict_put("NeedAppearances", PdfObject::new_bool(true)).unwrap();
        doc.save(flagged.to_str().unwrap()).unwrap();
    }
    let need = |path: &Path| -> Option<bool> {
        open_pw(path, None).catalog().unwrap().get_dict("AcroForm").unwrap().unwrap().get_dict("NeedAppearances").unwrap().map(|v| v.as_bool().unwrap())
    };
    let mut ws = Workspace::open(flagged.clone(), None).unwrap();
    set(&mut ws, 0, "adsoyad", text("Ali"));
    let written = t.0.join("yazildi.pdf");
    save_as(&mut ws, &written).unwrap();
    assert_eq!(need(&written), Some(true), "the flag is left alone");
    let (src, dst) = (open_pw(&flagged, None), open_pw(&written, None));
    for name in ["aciklama", "tckn", "posta", "kabul", "cinsiyet", "il", "ilce", "diller", "gonder", "imza"] {
        assert_eq!(fingerprint(&widget_of(&src, 0, name)), fingerprint(&widget_of(&dst, 0, name)), "{name} stays byte for byte");
    }
    assert!(page_text(&written, None, 0, true).contains("Ali"));
}

/// Alan ve eklemenin yazıları aynı yazı tipini paylaşır: alt kümeleme ikisinin harflerini de korumalı.
#[test]
fn field_and_mark_text_both_survive_subsetting() {
    use crate::{FontName, Mark, MarkOp, RectPt, Rgb};
    let t = temp("share");
    let mut ws = Workspace::open(fixture("forms.pdf"), None).unwrap();
    set(&mut ws, 0, "adsoyad", text("AAA"));
    let mark = Mark::TextBox { rect: RectPt { x: 300., y: 40., w: 200., h: 30. }, text: "ZZZZ".into(), font: FontName::Arial, original: None, bake: false, size: 14., bold: false, italic: false, color: Rgb(0, 0, 200), upright: 0 };
    ws.apply_mark(0, MarkOp::Add(mark)).unwrap();
    let out = t.0.join("cikti.pdf");
    save_as(&mut ws, &out).unwrap();
    let got = page_text(&out, None, 0, true);
    assert!(got.contains("ZZZZ"), "the text box keeps its glyphs: {got:?}");
    assert!(got.contains("AAA"), "the field keeps its glyphs: {got:?}");
}

/// Kaynakta `/NeedAppearances` var, alanın değeri dolu ama dosyadaki görünüm bayat: sabitlenen dosyada değer görünmeli.
#[test]
fn flatten_need_appearances_uses_the_stored_value() {
    let t = temp("flatna");
    let input = t.0.join("bayat.pdf");
    {
        let doc = PdfDocument::open(fixture("forms.pdf").to_str().unwrap()).unwrap();
        let w = widget_of(&doc, 0, "adsoyad");
        let mut node = crate::fields_write::terminal_parent(&w).unwrap().unwrap_or(w);
        node.dict_put("V", PdfObject::new_string("Gercek Deger").unwrap()).unwrap();
        let mut form = doc.catalog().unwrap().get_dict("AcroForm").unwrap().unwrap();
        form.dict_put("NeedAppearances", PdfObject::new_bool(true)).unwrap();
        doc.save(input.to_str().unwrap()).unwrap();
    }
    let mut ws = Workspace::open(input, None).unwrap();
    let out = t.0.join("sabit.pdf");
    flat(&mut ws, &out).unwrap();
    let got: String = page_text(&out, None, 0, false).split_whitespace().collect();
    assert!(got.contains("GercekDeger"), "stored value is baked in: {got:?}");
}

#[test]
fn verify_visible_catches_a_missing_value() {
    let t = temp("vis");
    let mut ws = Workspace::open(fixture("forms.pdf"), None).unwrap();
    set(&mut ws, 0, "adsoyad", text("Ali Veli"));
    let out = t.0.join("cikti.pdf");
    save_as(&mut ws, &out).unwrap();
    let doc = open_pw(&out, None);
    let written = |v: &str| super::Written { visible: vec![vec![v.into()]], ..Default::default() };
    assert!(super::verify_visible(&doc, 0, &written("Ali Veli"), 0).is_ok());
    assert!(super::verify_visible(&doc, 0, &written("Zzyzx"), 0).is_err());
}

fn copy_of(t: &Temp, name: &str) -> PathBuf {
    let p = t.0.join(name);
    std::fs::copy(fixture("forms.pdf"), &p).unwrap();
    p
}

#[test]
fn write_over_the_primary_needs_the_full_pending_snapshot() {
    let t = temp("partial");
    let source = copy_of(&t, "belge.pdf");
    let mut ws = Workspace::open(source.clone(), None).unwrap();
    set(&mut ws, 0, "adsoyad", text("Ali"));
    set(&mut ws, 0, "posta", text("06000"));
    let pending = ws.pending_fields().unwrap();
    let only_name: crate::fields::FieldSnapshot = pending.iter().filter(|(k, _)| k.1 == "adsoyad").map(|(k, v)| (k.clone(), std::sync::Arc::clone(v))).collect();
    let partial = std::sync::Arc::new(only_name);
    // Geçerli dosyanın üzerine kısmi anlık görüntüyle yazım reddedilir; dosya ve bekleyenler değişmez.
    let before = std::fs::read(&source).unwrap();
    let mut req = request(&ws, &source, false);
    req.fields = Some(std::sync::Arc::clone(&partial));
    assert_eq!(ws.write(req).unwrap_err(), CoreError::InvalidField);
    assert_eq!(std::fs::read(&source).unwrap(), before);
    assert_eq!(ws.pending_fields().unwrap().len(), 2);
    // Başka dosyaya yazım istekteki anlık görüntüyü yazar (çalışma alanındakini değil) ve bekleyenleri bırakır.
    let other = t.0.join("baska.pdf");
    let mut req = request(&ws, &other, false);
    req.fields = Some(partial);
    ws.write(req).unwrap();
    assert_eq!(ws.pending_fields().unwrap().len(), 2);
    let mut reopened = Workspace::open(other, None).unwrap();
    assert_eq!(find(&mut reopened, 0, "adsoyad").value, text("Ali"));
    assert_eq!(find(&mut reopened, 0, "posta").value, text(""));
}

#[test]
fn hidden_radio_sibling_follows_the_group() {
    let t = temp("hidden");
    let input = t.0.join("gizli.pdf");
    {
        let doc = PdfDocument::open(fixture("forms.pdf").to_str().unwrap()).unwrap();
        let kids: Vec<_> = widgets(&doc, 0).into_iter().filter(|(n, _)| n == "cinsiyet").collect();
        let mut hidden = kids[1].1.clone();
        hidden.dict_put("F", PdfObject::new_int(2).unwrap()).unwrap();
        hidden.dict_put("AS", PdfObject::new_name("E").unwrap()).unwrap();
        let mut group = hidden.get_dict("Parent").unwrap().unwrap();
        group.dict_put("V", PdfObject::new_name("E").unwrap()).unwrap();
        doc.save(input.to_str().unwrap()).unwrap();
    }
    let mut ws = Workspace::open(input, None).unwrap();
    let visible: Vec<_> = ws.fields(0).unwrap().fields.into_iter().filter(|f| f.name == "cinsiyet").collect();
    assert_eq!(visible.len(), 1, "the hidden sibling is not offered");
    ws.set_field(0, visible[0].obj, toggle("K")).unwrap();
    let out = t.0.join("cikti.pdf");
    save_as(&mut ws, &out).unwrap();
    let states: Vec<String> = widgets_all(&open_pw(&out, None), 0)
        .into_iter()
        .filter(|(n, _)| n == "cinsiyet")
        .map(|(_, w)| w.get_dict("AS").unwrap().map(|a| String::from_utf8(a.as_name().unwrap()).unwrap()).unwrap_or_default())
        .collect();
    assert_eq!(states, ["K", "Off"], "the stale hidden sibling is switched off");
}

#[test]
fn list_verify_checks_cleared_selection_and_numeric_indices() {
    let mut ws = Workspace::open(fixture("forms.pdf"), None).unwrap();
    let view = find(&mut ws, 0, "diller");
    let doc = PdfDocument::open(fixture("forms.pdf").to_str().unwrap()).unwrap();
    let w = widget_of(&doc, 0, "diller");
    let mut node = crate::fields_write::terminal_parent(&w).unwrap().unwrap_or(w);
    node.dict_delete("V").unwrap();
    node.dict_delete("I").unwrap();
    assert!(super::list_objects_match(&doc, &view, &[]).unwrap(), "cleared and no indices");
    let mut stale = doc.new_array().unwrap();
    stale.array_push(PdfObject::new_int(1).unwrap()).unwrap();
    node.dict_put("I", stale).unwrap();
    assert!(!super::list_objects_match(&doc, &view, &[]).unwrap(), "a cleared selection with a stale /I fails");
    let mut junk = doc.new_array().unwrap();
    junk.array_push(PdfObject::new_string("x").unwrap()).unwrap();
    node.dict_put("I", junk).unwrap();
    node.dict_put("V", PdfObject::new_string("a").unwrap()).unwrap();
    let FieldKind::List { options, .. } = &view.kind else { panic!() };
    // Sayı olmayan `/I` girdisi 0'a çevrilip kabul edilmez (ilk seçenek 0 numaralıdır).
    assert!(!super::list_objects_match(&doc, &view, &[options[0].export.clone()]).unwrap());
}

/// Doldur, kaydet, geri al, kaydet: geri alınan sürüm kaydedilen dosyanın eski sürümüdür; alanlar kaybolmaz.
#[test]
fn save_after_undo_keeps_the_fields() {
    let t = temp("undo");
    let source = copy_of(&t, "belge.pdf");
    let mut ws = Workspace::open(source.clone(), None).unwrap();
    set(&mut ws, 0, "adsoyad", text("Ali"));
    set(&mut ws, 0, "posta", text("06000"));
    ws.save(SaveTarget::Overwrite, u64::MAX, &Hooks::default(), false, Default::default()).unwrap();
    ws.undo().unwrap();
    let out = t.0.join("geri.pdf");
    let outcome = save_as(&mut ws, &out).unwrap();
    assert!(!outcome.warnings.contains(&crate::WriteWarning::FormFieldsDropped), "nothing dropped: {:?}", outcome.warnings);
    let mut reopened = Workspace::open(out, None).unwrap();
    assert!(reopened.form_info().has_fields, "the form survives");
    assert_eq!(find(&mut reopened, 0, "adsoyad").value, text("Ali"), "the state as of that history point");
    assert_eq!(find(&mut reopened, 0, "posta").value, text(""), "the undone value is gone");
    assert!(!find(&mut reopened, 0, "posta").readonly);
    // Karışık sayfalar (eski sürüm + yeni dosya) bugünkü kuralla: alanlar düşer, uyarı çıkar.
    drop(ws);
    let mut ws = Workspace::open(source, None).unwrap();
    set(&mut ws, 0, "adsoyad", text("Veli"));
    ws.save(SaveTarget::Overwrite, u64::MAX, &Hooks::default(), false, Default::default()).unwrap();
    ws.undo().unwrap();
    let primary = ws.primary as u32;
    let old = ws.list()[0];
    ws.apply(vec![old, crate::PageRef { source: primary, page: 1, rotation: 0 }]).unwrap();
    let mixed = t.0.join("karisik.pdf");
    let outcome = save_as(&mut ws, &mixed).unwrap();
    assert!(outcome.warnings.contains(&crate::WriteWarning::FormFieldsDropped), "{:?}", outcome.warnings);
}

#[test]
fn flatten_rejects_any_open_source_file() {
    let t = temp("flatany");
    let (a, b) = (copy_of(&t, "a.pdf"), copy_of(&t, "b.pdf"));
    let mut ws = Workspace::open(a, None).unwrap();
    ws.add_source(b.clone(), None).unwrap();
    let before = std::fs::read(&b).unwrap();
    assert_eq!(flat(&mut ws, &b).unwrap_err(), CoreError::FlattenSameFile);
    assert_eq!(std::fs::read(&b).unwrap(), before);
}

#[test]
fn verify_values_checks_each_widget_state() {
    let t = temp("states");
    let mut ws = Workspace::open(fixture("forms.pdf"), None).unwrap();
    let kids: Vec<_> = ws.fields(0).unwrap().fields.into_iter().filter(|f| f.name == "cinsiyet").collect();
    ws.set_field(0, kids[1].obj, toggle("E")).unwrap();
    let out = t.0.join("cikti.pdf");
    save_as(&mut ws, &out).unwrap();
    let doc = open_pw(&out, None);
    let keys: Vec<String> = widgets(&doc, 0).iter().filter(|(n, _)| n == "cinsiyet").map(|(_, w)| super::rect_key(w).unwrap()).collect();
    let written = |first: Option<&str>, second: Option<&str>| super::Written {
        pages: vec![true, false],
        expected: vec![super::Expect { name: "cinsiyet".into(), class: 2, value: toggle("E") }],
        groups: vec![super::Group { name: "cinsiyet".into(), class: 2, expected: vec![(0, keys[0].clone(), first.map(Into::into)), (0, keys[1].clone(), second.map(Into::into))] }],
        ..Default::default()
    };
    assert!(super::verify_values(&doc, &written(None, Some("E"))).is_ok());
    // Grup değeri tutsa da kutuların `/AS` durumu başka bir kutuyu seçili gösteriyorsa reddedilir.
    assert!(super::verify_values(&doc, &written(Some("E"), None)).is_err());
}

/// `objs[i]`, `i + 1` numaralı nesnenin gövdesidir (1 = katalog).
fn raw_pdf(objs: &[String]) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (i, body) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n{body}\nendobj\n", i + 1).bytes());
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).bytes());
    for offset in offsets {
        out.extend(format!("{offset:010} 00000 n \n").bytes());
    }
    out.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).bytes());
    out
}

fn raw_file(t: &Temp, name: &str, objs: &[String]) -> PathBuf {
    let path = t.0.join(name);
    std::fs::write(&path, raw_pdf(objs)).unwrap();
    path
}

fn stream(content: &str, dict: &str) -> String {
    format!("<< {dict} /Length {} >>\nstream\n{content}\nendstream", content.len())
}

#[test]
fn base_is_chosen_by_file_identity_not_path_spelling() {
    let t = temp("ident");
    let source = copy_of(&t, "belge.pdf");
    let mut ws = Workspace::open(source, None).unwrap();
    set(&mut ws, 0, "adsoyad", text("Ali"));
    set(&mut ws, 0, "posta", text("06000"));
    ws.save(SaveTarget::Overwrite, u64::MAX, &Hooks::default(), false, Default::default()).unwrap();
    ws.undo().unwrap();
    // Yedek kaynağın yolu aynı dosyanın başka bir yazılışı olur (büyük harfli ad; Windows'ta aynı dosya).
    let old = ws.list()[0].source as usize;
    assert_ne!(old, ws.primary);
    ws.sources[old].path = t.0.join("BELGE.PDF");
    let out = t.0.join("geri.pdf");
    let outcome = save_as(&mut ws, &out).unwrap();
    assert!(!outcome.warnings.contains(&crate::WriteWarning::FormFieldsDropped), "{:?}", outcome.warnings);
    assert!(Workspace::open(out, None).unwrap().form_info().has_fields);
}

/// 2 sayfa, bir seçenek grubunun kutuları farklı sayfalarda: A (sayfa 1) ve B (sayfa 2).
fn cross_page_radio(rect_b: &str) -> Vec<String> {
    let kid = |page: u32, rect: &str, on: &str| {
        format!("<< /Type /Annot /Subtype /Widget /Parent 8 0 R /P {page} 0 R /Rect [{rect}] /F 4 /AS /Off /AP << /N << /{on} 5 0 R /Off 5 0 R >> >> >>")
    };
    vec![
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [8 0 R] /DA (/Helv 0 Tf 0 g) >> >>".into(),
        "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Annots [6 0 R] >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Annots [7 0 R] >>".into(),
        stream("0 g", "/Type /XObject /Subtype /Form /BBox [0 0 10 10]"),
        kid(3, "10 10 30 30", "A"),
        kid(4, rect_b, "B"),
        "<< /FT /Btn /Ff 32768 /T (g) /Kids [6 0 R 7 0 R] >>".into(),
    ]
}

#[test]
fn extract_and_split_with_the_selected_sibling_on_an_omitted_page() {
    let t = temp("cross");
    let path = raw_file(&t, "iki.pdf", &cross_page_radio("50 50 70 70"));
    let mut ws = Workspace::open(path, None).unwrap();
    let b = ws.fields(1).unwrap().fields[0].obj;
    ws.set_field(1, b, toggle("B")).unwrap();
    // Seçili kutu çıktıda yok: kalan kardeş kapalı kalmalı, kayıt başarısız olmamalı.
    let (part, _) = ws.extract(ws.list()[..1].to_vec(), &t.0, "p").unwrap();
    let mut first = Workspace::open(part, None).unwrap();
    assert_eq!(first.fields(0).unwrap().fields[0].value, FieldValue::Toggle(None));
    let report = ws.split(vec![vec![0], vec![1]], &t.0, "b", None);
    assert!(report.failed.is_none(), "{:?}", report.failed);
    let mut second = Workspace::open(report.written[1].clone(), None).unwrap();
    assert_eq!(second.fields(0).unwrap().fields[0].value, toggle("B"));
}

/// İki kardeş aynı açık durum adını taşır (`RadiosInUnison` yok): seçim yer değiştirirse denetim reddeder.
#[test]
fn radio_verify_compares_each_widget_not_just_the_name() {
    let t = temp("swap");
    let kid = |rect: &str| format!("<< /Type /Annot /Subtype /Widget /Parent 8 0 R /Rect [{rect}] /F 4 /AS /Off /AP << /N << /Yes 5 0 R /Off 5 0 R >> >> >>");
    let objs = vec![
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [8 0 R] /DA (/Helv 0 Tf 0 g) >> >>".into(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Annots [6 0 R 7 0 R] >>".into(),
        "<< >>".into(),
        stream("0 g", "/Type /XObject /Subtype /Form /BBox [0 0 10 10]"),
        kid("72 100 90 118"),
        kid("120 100 138 118"),
        "<< /FT /Btn /Ff 32768 /T (g) /Kids [6 0 R 7 0 R] >>".into(),
    ];
    let path = raw_file(&t, "ikiz.pdf", &objs);
    let mut ws = Workspace::open(path, None).unwrap();
    let kids: Vec<_> = ws.fields(0).unwrap().fields.into_iter().filter(|f| f.name == "g").collect();
    assert_eq!(kids.len(), 2);
    ws.set_field(0, kids[1].obj, toggle("Yes")).unwrap();
    let out = t.0.join("cikti.pdf");
    save_as(&mut ws, &out).unwrap();
    let doc = open_pw(&out, None);
    let keys: Vec<String> = widgets_all(&doc, 0).iter().map(|(_, w)| super::rect_key(w).unwrap()).collect();
    let group = |first: Option<&str>, second: Option<&str>| super::Written {
        pages: vec![true],
        expected: vec![super::Expect { name: "g".into(), class: 2, value: toggle("Yes") }],
        groups: vec![super::Group { name: "g".into(), class: 2, expected: vec![(0, keys[0].clone(), first.map(Into::into)), (0, keys[1].clone(), second.map(Into::into))] }],
        ..Default::default()
    };
    assert!(super::verify_values(&doc, &group(None, Some("Yes"))).is_ok());
    assert!(super::verify_values(&doc, &group(Some("Yes"), None)).is_err(), "swapped selection is caught");
}

#[test]
fn flatten_does_not_leak_into_pages_sharing_contents() {
    // Regresyon: MuPDF bake ortak `/Contents` dizisine eklemiyor (sayfa başına yeni dizi kuruyor); bu davranış değişirse yakalanır.
    let t = temp("shared");
    let page = |annots: &str| format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 5 0 R {annots} /Resources << /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >> >>");
    let objs = vec![
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [6 0 R] /DA (/Helv 12 Tf 0 g) >> >>".into(),
        "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>".into(),
        page("/Annots [6 0 R]"),
        page(""),
        // Ortak `/Contents` bir dizi: sabitleme basılan çizimi bu diziye eklerdi.
        "[7 0 R]".into(),
        "<< /Type /Annot /Subtype /Widget /FT /Tx /T (a) /P 3 0 R /Rect [20 20 180 50] /F 4 >>".into(),
        stream("BT /F1 12 Tf 20 180 Td (Common) Tj ET", ""),
    ];
    let path = raw_file(&t, "ortak.pdf", &objs);
    let mut ws = Workspace::open(path, None).unwrap();
    set(&mut ws, 0, "a", text("ZetaValue"));
    let out = t.0.join("sabit.pdf");
    flat(&mut ws, &out).unwrap();
    assert!(page_text(&out, None, 0, false).contains("ZetaValue"));
    let second = page_text(&out, None, 1, false);
    assert!(second.contains("Common") && !second.contains("ZetaValue"), "page 2 stays clean: {second:?}");
}

#[test]
fn visible_text_compare_normalises_ligatures() {
    assert!(super::text_present("Le\u{fb01} x", "Lefi x"));
    assert!(super::text_present("Lefi x", "Le\u{fb01} x"));
    assert!(!super::text_present("Lefi x", "Lefo x"));
}

/// Aynı dikdörtgenli iki kutu farklı sayfalarda: kimlik sayfa numarasını da içerir, kayıt yanlışlıkla reddedilmez.
#[test]
fn radio_widgets_with_identical_rects_on_two_pages_verify() {
    let t = temp("samerect");
    let path = raw_file(&t, "iki.pdf", &cross_page_radio("10 10 30 30"));
    let mut ws = Workspace::open(path, None).unwrap();
    let b = ws.fields(1).unwrap().fields[0].obj;
    ws.set_field(1, b, toggle("B")).unwrap();
    let out = t.0.join("cikti.pdf");
    save_as(&mut ws, &out).unwrap();
    let mut reopened = Workspace::open(out, None).unwrap();
    assert_eq!(reopened.fields(0).unwrap().fields[0].value, FieldValue::Toggle(None));
    assert_eq!(reopened.fields(1).unwrap().fields[0].value, toggle("B"));
}

/// İlgisiz, bozuk (dikdörtgeni olmayan) bir alan kaydı bozmaz.
#[test]
fn unrelated_widget_without_a_rect_does_not_fail_the_save() {
    let t = temp("norect");
    let kid = |rect: &str| format!("<< /Type /Annot /Subtype /Widget /Parent 9 0 R /Rect [{rect}] /F 4 /AS /Off /AP << /N << /Yes 5 0 R /Off 5 0 R >> >> >>");
    let objs = vec![
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [9 0 R 8 0 R] /DA (/Helv 0 Tf 0 g) >> >>".into(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Annots [6 0 R 7 0 R 8 0 R] >>".into(),
        "<< >>".into(),
        stream("0 g", "/Type /XObject /Subtype /Form /BBox [0 0 10 10]"),
        kid("72 100 90 118"),
        kid("120 100 138 118"),
        "<< /Type /Annot /Subtype /Widget /FT /Tx /T (u) /F 4 >>".into(),
        "<< /FT /Btn /Ff 32768 /T (g) /Kids [6 0 R 7 0 R] >>".into(),
    ];
    let path = raw_file(&t, "bozuk.pdf", &objs);
    let mut ws = Workspace::open(path, None).unwrap();
    let kids: Vec<_> = ws.fields(0).unwrap().fields.into_iter().filter(|f| f.name == "g").collect();
    ws.set_field(0, kids[1].obj, toggle("Yes")).unwrap();
    let out = t.0.join("cikti.pdf");
    save_as(&mut ws, &out).unwrap();
    let mut reopened = Workspace::open(out, None).unwrap();
    let picked: Vec<bool> = reopened.fields(0).unwrap().fields.iter().filter(|f| f.name == "g").map(|f| f.value == toggle("Yes")).collect();
    assert_eq!(picked, [false, true]);
}

/// Sayfalar `/Contents` dizisini VE `/Resources` sözlüğünü paylaşır; alan yalnız 1. sayfada.
#[test]
fn flatten_does_not_leak_into_pages_sharing_contents_and_resources() {
    let t = temp("sharedres");
    let page = |annots: &str| format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 5 0 R /Resources 8 0 R {annots} >>");
    let objs = vec![
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [6 0 R] /DA (/Helv 12 Tf 0 g) >> >>".into(),
        "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>".into(),
        page("/Annots [6 0 R]"),
        page(""),
        "[7 0 R]".into(),
        "<< /Type /Annot /Subtype /Widget /FT /Tx /T (a) /P 3 0 R /Rect [20 20 180 50] /F 4 >>".into(),
        stream("BT /F1 12 Tf 20 180 Td (Common) Tj ET", ""),
        "<< /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >>".into(),
    ];
    let path = raw_file(&t, "ortak2.pdf", &objs);
    let mut ws = Workspace::open(path, None).unwrap();
    set(&mut ws, 0, "a", text("ZetaValue"));
    let out = t.0.join("sabit.pdf");
    flat(&mut ws, &out).unwrap();
    assert!(page_text(&out, None, 0, false).contains("ZetaValue"));
    let second = page_text(&out, None, 1, false);
    assert!(second.contains("Common") && !second.contains("ZetaValue"), "page 2 stays clean: {second:?}");
}

/// Farklı kaydet, geri al, kaydet: geri alınan sayfalar eski dosyadan (dosya destekli, farklı yol) gelir; alanlar ve bekleyen değerler kalır.
#[test]
fn save_as_undo_save_keeps_the_form() {
    let t = temp("asundo");
    let source = copy_of(&t, "a.pdf");
    let mut ws = Workspace::open(source, None).unwrap();
    set(&mut ws, 0, "adsoyad", text("Ali"));
    set(&mut ws, 0, "posta", text("06000"));
    let b = t.0.join("b.pdf");
    save_as(&mut ws, &b).unwrap();
    ws.undo().unwrap();
    let outcome = ws.save(SaveTarget::Overwrite, u64::MAX, &Hooks::default(), false, Default::default()).unwrap();
    assert!(!outcome.warnings.contains(&crate::WriteWarning::FormFieldsDropped), "{:?}", outcome.warnings);
    drop(ws);
    let mut reopened = Workspace::open(b, None).unwrap();
    assert!(reopened.form_info().has_fields);
    assert_eq!(find(&mut reopened, 0, "adsoyad").value, text("Ali"));
    assert_eq!(find(&mut reopened, 0, "posta").value, text(""));
}

/// Genel yazım yolu (çalışan iş parçacığı) sabitleyerek açık dosyanın üzerine yazamaz.
#[test]
fn worker_flatten_write_cannot_replace_the_open_file() {
    let t = temp("wflat");
    let path = copy_of(&t, "belge.pdf");
    let before = std::fs::read(&path).unwrap();
    let w = crate::DocWorker::spawn(path.clone(), None).unwrap();
    let req = crate::WriteRequest {
        merge: false,
        options: Default::default(),
        pages: w.pages().unwrap(),
        target: path.clone(),
        keep_encryption: true,
        outline: OutlinePolicy::Remap,
        allow_replace: true,
        marks: None,
        fields: None,
        flatten: true,
        redactions: None,
        clean_metadata: false,
        page_info: None,
    };
    assert_eq!(w.write(req).unwrap_err(), CoreError::FlattenSameFile);
    drop(w);
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

/// Aynı sayfada aynı dikdörtgeni paylaşan iki seçenek (biri gizli, üstte ya da altta): kayıt yanlışlıkla reddedilmez.
#[test]
fn layered_radio_options_with_a_shared_rect_verify() {
    let t = temp("layer");
    let kid = |extra: &str| format!("<< /Type /Annot /Subtype /Widget /Parent 8 0 R /Rect [72 100 90 118] /AS /Off {extra} /AP << /N << /Yes 5 0 R /Off 5 0 R >> >> >>");
    let objs = vec![
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [8 0 R] /DA (/Helv 0 Tf 0 g) >> >>".into(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Annots [6 0 R 7 0 R] >>".into(),
        "<< >>".into(),
        stream("0 g", "/Type /XObject /Subtype /Form /BBox [0 0 10 10]"),
        kid("/F 2"),
        kid("/F 4"),
        "<< /FT /Btn /Ff 32768 /T (g) /Kids [6 0 R 7 0 R] >>".into(),
    ];
    let path = raw_file(&t, "katman.pdf", &objs);
    let mut ws = Workspace::open(path, None).unwrap();
    let visible: Vec<_> = ws.fields(0).unwrap().fields.into_iter().filter(|f| f.name == "g").collect();
    assert_eq!(visible.len(), 1);
    ws.set_field(0, visible[0].obj, toggle("Yes")).unwrap();
    let out = t.0.join("cikti.pdf");
    save_as(&mut ws, &out).unwrap();
    let states: Vec<bool> = widgets_all(&open_pw(&out, None), 0)
        .into_iter()
        .filter(|(n, _)| n == "g")
        .map(|(_, w)| w.get_dict("AS").unwrap().is_some_and(|a| a.as_name().unwrap() == b"Yes"))
        .collect();
    assert_eq!(states, [false, true], "only the visible option is selected");
}

/// Dikdörtgeni olmayan (bozuk) kardeşe, grup değişirken bile dokunulmaz.
#[test]
fn malformed_sibling_is_left_untouched() {
    let t = temp("malsib");
    let kid = |rect: &str, state: &str| format!("<< /Type /Annot /Subtype /Widget /Parent 10 0 R {rect} /F 4 /AS /{state} /AP << /N << /Yes 5 0 R /Off 5 0 R >> >> >>");
    let objs = vec![
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [10 0 R] /DA (/Helv 0 Tf 0 g) >> >>".into(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Annots [6 0 R 7 0 R 8 0 R 9 0 R] >>".into(),
        "<< >>".into(),
        stream("0 g", "/Type /XObject /Subtype /Form /BBox [0 0 10 10]"),
        kid("/Rect [72 100 90 118]", "Off"),
        kid("/Rect [120 100 138 118]", "Off"),
        kid("", "Yes"),
        // Beş sayılı dikdörtgen de bozuk sayılır.
        kid("/Rect [1 2 3 4 5]", "Yes"),
        "<< /FT /Btn /Ff 32768 /T (g) /Kids [6 0 R 7 0 R 8 0 R 9 0 R] >>".into(),
    ];
    let path = raw_file(&t, "bozuk.pdf", &objs);
    let broken = |doc: &PdfDocument| {
        let list: Vec<String> = widgets_all(doc, 0)
            .into_iter()
            .filter(|(_, w)| w.get_dict("Rect").unwrap().is_none_or(|r| r.len().unwrap() != 4))
            .map(|(_, w)| fingerprint(&w))
            .collect();
        assert_eq!(list.len(), 2, "both malformed siblings are there");
        list
    };
    let before = broken(&open_pw(&path, None));
    let mut ws = Workspace::open(path, None).unwrap();
    let kids: Vec<_> = ws.fields(0).unwrap().fields.into_iter().filter(|f| f.name == "g").collect();
    ws.set_field(0, kids[0].obj, toggle("Yes")).unwrap();
    let out = t.0.join("cikti.pdf");
    save_as(&mut ws, &out).unwrap();
    assert_eq!(before, broken(&open_pw(&out, None)), "the malformed sibling keeps its stale state");
}

/// Şifreli A açık, B'nin (şifresiz) bütün sayfaları eklenir, A'nın sayfaları silinir: taban A kalır (şifre, izinler), B'nin alanları K1 ile düşer.
#[test]
fn unrelated_source_pages_do_not_become_the_base() {
    let t = temp("unrelated");
    let b = copy_of(&t, "b.pdf");
    let mut ws = Workspace::open(fixture("forms_encrypted.pdf"), Some("test123".into())).unwrap();
    let info = ws.add_source(b, None).unwrap();
    let pages: Vec<crate::PageRef> = (0..info.pages.len() as u32).map(|page| crate::PageRef { source: info.source, page, rotation: 0 }).collect();
    ws.apply(pages).unwrap();
    let out = t.0.join("cikti.pdf");
    let outcome = save_as(&mut ws, &out).unwrap();
    assert!(outcome.warnings.contains(&crate::WriteWarning::FormFieldsDropped), "{:?}", outcome.warnings);
    assert_eq!(Workspace::open(out.clone(), None).err(), Some(CoreError::NeedsPassword), "A's encryption is kept");
    assert!(!Workspace::open(out, Some("test123".into())).unwrap().form_info().has_fields);
}

/// Şifreli A, içe aktarılan şifresiz B; A, B'nin dosyasının üzerine Farklı kaydedilir (B'nin yedeği B'nin bayrağını korur), B'nin
/// sayfalarına geri alınıp kaydedilir: çıktı A'nın şifresini taşır (taban birincil, B'nin sayfaları K1).
#[test]
fn backup_of_an_unrelated_source_stays_unrelated() {
    let t = temp("backupflag");
    let b = copy_of(&t, "b.pdf");
    let mut ws = Workspace::open(fixture("forms_encrypted.pdf"), Some("test123".into())).unwrap();
    let info = ws.add_source(b.clone(), None).unwrap();
    let b_pages: Vec<crate::PageRef> = (0..info.pages.len() as u32).map(|page| crate::PageRef { source: info.source, page, rotation: 0 }).collect();
    let a_pages = ws.list().to_vec();
    ws.apply(b_pages).unwrap();
    ws.apply(a_pages).unwrap();
    ws.save(SaveTarget::As(b), u64::MAX, &Hooks::default(), false, Default::default()).unwrap();
    ws.undo().unwrap();
    let out = t.0.join("cikti.pdf");
    let outcome = save_as(&mut ws, &out).unwrap();
    assert!(outcome.warnings.contains(&crate::WriteWarning::FormFieldsDropped), "{:?}", outcome.warnings);
    assert_eq!(Workspace::open(out, None).err(), Some(CoreError::NeedsPassword), "A's password protection is kept");
}

/// Başarısız Farklı kaydet (yedek bütçesi bitti, hedef kilitli) eski kaynağı yeniden açar; kaynak kendi bayrağını korur: geri al + kaydet alanları korur.
#[test]
fn failed_save_as_recovery_keeps_the_source_lineage() {
    let t = temp("recover");
    let a = copy_of(&t, "a.pdf");
    let mut ws = Workspace::open(a.clone(), None).unwrap();
    set(&mut ws, 0, "adsoyad", text("Ali"));
    ws.save(SaveTarget::As(t.0.join("b.pdf")), u64::MAX, &Hooks::default(), false, Default::default()).unwrap();
    let hooks = Hooks { fail_rename: true, ..Default::default() };
    assert_eq!(ws.save(SaveTarget::As(a), 0, &hooks, false, Default::default()).unwrap_err(), CoreError::Locked);
    ws.undo().unwrap();
    let out = t.0.join("cikti.pdf");
    let outcome = save_as(&mut ws, &out).unwrap();
    assert!(!outcome.warnings.contains(&crate::WriteWarning::FormFieldsDropped), "{:?}", outcome.warnings);
    let reopened = Workspace::open(out, None).unwrap();
    assert!(reopened.form_info().has_fields);
}

/// Kaydet, geri al (bekleyen eski değer): Ayır ve Çıkar geri alınan sürümün değerini yazar.
#[test]
fn split_and_extract_after_undo_use_the_active_version() {
    let t = temp("splitundo");
    let source = copy_of(&t, "belge.pdf");
    let mut ws = Workspace::open(source, None).unwrap();
    set(&mut ws, 0, "adsoyad", text("Ali"));
    set(&mut ws, 0, "adsoyad", text("Veli"));
    ws.save(SaveTarget::Overwrite, u64::MAX, &Hooks::default(), false, Default::default()).unwrap();
    ws.undo().unwrap();
    let report = ws.split(vec![vec![0]], &t.0, "bol", None);
    assert!(report.failed.is_none(), "{:?}", report.failed);
    let mut part = Workspace::open(report.written[0].clone(), None).unwrap();
    assert_eq!(find(&mut part, 0, "adsoyad").value, text("Ali"), "split writes the undone version");
    let (path, _) = ws.extract(ws.list()[..1].to_vec(), &t.0, "cikar").unwrap();
    let mut part = Workspace::open(path, None).unwrap();
    assert_eq!(find(&mut part, 0, "adsoyad").value, text("Ali"), "extract writes the undone version");
}

/// Açılır liste değeri satır sonu içerir: çizim ilk satırı çizer, denetim de yalnız onu arar.
#[test]
fn combo_value_with_a_line_break_saves() {
    let t = temp("combobr");
    let mut ws = Workspace::open(fixture("forms.pdf"), None).unwrap();
    set(&mut ws, 0, "ilce", choice(&["Birinci\nIkinci"]));
    let out = t.0.join("cikti.pdf");
    save_as(&mut ws, &out).unwrap();
    assert!(page_text(&out, None, 0, true).contains("Birinci"));
    let mut reopened = Workspace::open(out, None).unwrap();
    assert_eq!(find(&mut reopened, 0, "ilce").value, choice(&["Birinci\nIkinci"]));
}

/// MuPDF sabitlerken `/XObject /Annot<n>` kaynağını ezer: sayfa aynı adı kendi çiziminde kullanıyorsa sabitleme güvenle reddedilir.
#[test]
fn flatten_refuses_a_page_that_already_uses_the_annot_resource_name() {
    let t = temp("annotname");
    let objs = vec![
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [6 0 R] /DA (/Helv 12 Tf 0 g) >> >>".into(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 5 0 R /Annots [6 0 R] /Resources << /XObject << /Annot6 7 0 R >> >> >>".into(),
        "<< >>".into(),
        stream("/Annot6 Do", ""),
        "<< /Type /Annot /Subtype /Widget /FT /Tx /T (a) /P 3 0 R /Rect [20 20 180 50] /F 4 >>".into(),
        stream("1 0 0 rg 0 0 50 50 re f", "/Type /XObject /Subtype /Form /BBox [0 0 50 50]"),
    ];
    let path = raw_file(&t, "kirmizi.pdf", &objs);
    let mut ws = Workspace::open(path, None).unwrap();
    set(&mut ws, 0, "a", text("x"));
    let out = t.0.join("sabit.pdf");
    assert_eq!(flat(&mut ws, &out).unwrap_err(), CoreError::FormVerifyFailed);
    assert!(!out.exists(), "nothing was written");
    assert!(!ws.field_snapshot_is_empty(), "the tab is unchanged");
}
