//! Kaydedilmemiş form değerlerinin ekranda, küçük resimde ve yazdırmada görünmesi (Task 4).
use super::*;
use crate::fields::{FieldValue, FieldView};
use crate::workspace::Workspace;
use crate::{Mark, MarkOp, PointPt};
use std::path::{Path, PathBuf};
use std::time::Instant;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures").join(name)
}

fn text(s: &str) -> FieldValue {
    FieldValue::Text(s.into())
}

fn toggle(on: &str) -> FieldValue {
    FieldValue::Toggle(Some(on.into()))
}

struct Shot {
    width: usize,
    samples: Vec<u8>,
    n: usize,
}

impl Shot {
    fn px(&self, x: usize, y: usize) -> [u8; 3] {
        let i = (y * self.width + x) * self.n;
        [self.samples[i], self.samples[i + 1], self.samples[i + 2]]
    }

    /// Koyu piksel sayısı kutunun `inset` kadar içinde (kenarlık ve zemin sayılmasın).
    fn dark(&self, r: crate::RectPt, inset: f32) -> usize {
        let (x0, y0) = ((r.x + inset) as usize, (r.y + inset) as usize);
        let (x1, y1) = (((r.x + r.w - inset) as usize).min(self.width - 1), (r.y + r.h - inset) as usize);
        let mut n = 0;
        for y in y0..y1 {
            for x in x0..x1 {
                n += usize::from(self.px(x, y).iter().all(|c| *c < 110));
            }
        }
        n
    }

    /// Koyu piksellerin x aralığı (yalnız kutunun içinde).
    fn dark_span(&self, r: crate::RectPt, inset: f32) -> Option<(usize, usize)> {
        let (x0, y0) = ((r.x + inset) as usize, (r.y + inset) as usize);
        let (x1, y1) = (((r.x + r.w - inset) as usize).min(self.width - 1), (r.y + r.h - inset) as usize);
        let xs: Vec<usize> = (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).filter(|&(x, y)| self.px(x, y).iter().all(|c| *c < 110)).map(|p| p.0).collect();
        Some((*xs.iter().min()?, *xs.iter().max()?))
    }
}

fn shot(ws: &Workspace, index: u32, screen: bool) -> Shot {
    let (list, ctm, _) = ws.display_list(ws.page_ref(index).unwrap(), 1., screen).unwrap();
    let pix = list.to_pixmap(&ctm, &Colorspace::device_rgb(), false).unwrap();
    Shot { width: pix.width() as usize, samples: pix.samples().to_vec(), n: pix.n() as usize }
}

fn field(ws: &mut Workspace, page: u32, name: &str) -> FieldView {
    ws.fields(page).unwrap().fields.into_iter().find(|f| f.name == name).unwrap_or_else(|| panic!("no field {name}"))
}

fn set(ws: &mut Workspace, page: u32, name: &str, value: FieldValue) -> FieldView {
    let f = field(ws, page, name);
    ws.set_field(page, f.obj, value).unwrap();
    f
}

fn forms() -> Workspace {
    Workspace::open(fixture("forms.pdf"), None).unwrap()
}

fn temp_pages() -> usize {
    TEMP_PAGES.with(std::cell::Cell::get)
}

#[test]
fn render_shows_unsaved_text_value() {
    let mut ws = forms();
    let f = field(&mut ws, 0, "adsoyad");
    let before = shot(&ws, 0, true);
    assert_eq!(before.dark(f.rect, 3.), 0, "empty field has no ink");
    ws.set_field(0, f.obj, text("Ayşe Yılmaz")).unwrap();
    let after = shot(&ws, 0, true);
    assert!(after.dark(f.rect, 3.) > 40, "value drawn: {}", after.dark(f.rect, 3.));
    // Alanın dışı değişmedi.
    let other = field(&mut ws, 0, "aciklama").rect;
    assert_eq!(before.dark(other, 0.), after.dark(other, 0.));
    // Aynı çıktı küçük resim ve yazdırma yolunda da (screen = false).
    assert!(shot(&ws, 0, false).dark(f.rect, 3.) > 40);
    // Geri alınca özgün görünüm.
    ws.undo().unwrap();
    assert_eq!(shot(&ws, 0, true).samples, before.samples);
}

#[test]
fn render_shows_value_on_every_page_of_the_name() {
    let mut ws = forms();
    set(&mut ws, 0, "adsoyad", text("Ayşe Yılmaz"));
    let second = field(&mut ws, 1, "adsoyad");
    assert!(shot(&ws, 1, true).dark(second.rect, 3.) > 40);
}

#[test]
fn render_shows_checkbox_and_radio_state() {
    let mut ws = forms();
    let check = field(&mut ws, 0, "kabul");
    let radios: Vec<FieldView> = ws.fields(0).unwrap().fields.into_iter().filter(|f| f.name == "cinsiyet").collect();
    let before = shot(&ws, 0, true);
    ws.set_field(0, check.obj, toggle("Yes")).unwrap();
    let on = shot(&ws, 0, true);
    assert!(on.dark(check.rect, 1.) > before.dark(check.rect, 1.) + 5, "tick drawn");
    ws.set_field(0, radios[1].obj, toggle("E")).unwrap();
    let chosen = shot(&ws, 0, true);
    assert!(chosen.dark(radios[1].rect, 1.) > on.dark(radios[1].rect, 1.) + 5, "dot drawn in the chosen box");
    assert_eq!(chosen.dark(radios[0].rect, 1.), on.dark(radios[0].rect, 1.), "sibling stays empty");
    // Seçimi kardeşe taşı: eskisi boşalır.
    ws.set_field(0, radios[0].obj, toggle("K")).unwrap();
    let moved = shot(&ws, 0, true);
    assert!(moved.dark(radios[0].rect, 1.) > on.dark(radios[0].rect, 1.) + 5);
    assert_eq!(moved.dark(radios[1].rect, 1.), on.dark(radios[1].rect, 1.), "previous box is empty again");
    // Onayı kapat.
    ws.set_field(0, check.obj, FieldValue::Toggle(None)).unwrap();
    assert_eq!(shot(&ws, 0, true).dark(check.rect, 1.), before.dark(check.rect, 1.));
}

#[test]
fn render_shows_choice_values() {
    let mut ws = forms();
    let (combo, list) = (field(&mut ws, 0, "il"), field(&mut ws, 0, "diller"));
    let before = shot(&ws, 0, true);
    ws.set_field(0, combo.obj, FieldValue::Choice(vec!["İstanbul".into()])).unwrap();
    ws.set_field(0, list.obj, FieldValue::Choice(vec!["Turkce".into(), "Almanca".into()])).unwrap();
    let after = shot(&ws, 0, true);
    assert!(after.dark(combo.rect, 3.) > before.dark(combo.rect, 3.) + 20, "combo label drawn");
    // Liste kutusunda seçili iki satır vurgulanır (açık mavi); seçenekler boş kutuda hiç çizilmiyordu.
    let blue = |s: &Shot| (list.rect.y as usize..(list.rect.y + list.rect.h) as usize).flat_map(|y| (list.rect.x as usize..(list.rect.x + list.rect.w) as usize).map(move |x| (x, y))).filter(|&(x, y)| { let p = s.px(x, y); i32::from(p[2]) > i32::from(p[0]) + 40 }).count();
    assert!(blue(&after) > 200, "highlight drawn: {}", blue(&after));
    assert!(after.dark(list.rect, 3.) > 40, "option labels drawn");
}

#[test]
fn render_noap_field_from_value() {
    let mut ws = Workspace::open(fixture("forms_noap.pdf"), None).unwrap();
    let fields = ws.fields(0).unwrap().fields;
    let by = |n: &str| fields.iter().find(|f| f.name == n).unwrap().clone();
    let (check, list) = (by("onay"), by("liste"));
    let before = shot(&ws, 0, true);
    ws.set_field(0, check.obj, FieldValue::Toggle(None)).unwrap();
    let off = shot(&ws, 0, true);
    assert!(off.dark(check.rect, 1.) < before.dark(check.rect, 1.).max(1), "off hides the tick");
    set(&mut ws, 0, "yazi", text("Ayşe Çağlar (noap)"));
    set(&mut ws, 0, "liste", FieldValue::Choice(vec!["Iki".into()]));
    let after = shot(&ws, 0, true);
    assert!(after.dark(by("yazi").rect, 3.) > 40);
    assert!(after.dark(list.rect, 3.) > 20);
}

#[test]
fn render_noap_checkbox_draws_our_own_tick() {
    // Özgün durum kapalı ve `/AP`'siz: açık duruma getirilince çizilen tik bizim ürettiğimizdir (dosyada hiç görünüm yok).
    let path = raw_pdf("noap_on", "", &[vec!["/FT /Btn /T (c) /Rect [72 560 90 578] /DA (/ZaDb 0 Tf 1 0 0 rg)".into()]]);
    let mut ws = Workspace::open(path.clone(), None).unwrap();
    let check = field(&mut ws, 0, "c");
    let before = shot(&ws, 0, true);
    assert_eq!(before.dark(check.rect, 1.), 0, "nothing in the file");
    ws.set_field(0, check.obj, toggle("Yes")).unwrap();
    shot(&ws, 0, true);
    // Yalnız bizim üretecimizin yazdığı: `/AP /N /Yes` akışı vardır ve rengi `/DA`'dan gelir (MuPDF `/AS`'ten tik uyduramaz).
    let cache = ws.field_store.temp.borrow();
    let (_, widget) = cache[&(0, 0)].objects_of(check.obj).unwrap();
    let stream = widget.get_dict("AP").unwrap().unwrap().get_dict("N").unwrap().unwrap().get_dict("Yes").unwrap().expect("our on-state stream").read_stream().unwrap();
    assert!(String::from_utf8_lossy(&stream).contains("1.0000 0.0000 0.0000 RG"), "colour from /DA: {}", String::from_utf8_lossy(&stream));
    let _ = std::fs::remove_file(path);
}

#[test]
fn render_turkish_value_glyphs() {
    let mut ws = forms();
    let f = set(&mut ws, 0, "adsoyad", text("ğüşıöç İ"));
    let shown = shot(&ws, 0, true);
    let (lo, hi) = shown.dark_span(f.rect, 3.).expect("ink");
    // Sekiz harf yaklaşık 60 px yer tutar; kırpılmış ya da boş kutu (tofu) bundan çok daha dar/çok daha geniş değil.
    assert!(hi - lo > 30 && hi - lo < 130, "span {}", hi - lo);
    let key = (0, 0);
    assert!(!ws.field_store.temp.borrow()[&key].missing_glyphs(), "Arial/Segoe cover every Turkish letter");
    // Arial'da olmayan, Segoe UI'de olan harf yedek yazı tipinden çizilir; ikisinde de olmayan harf bildirilir.
    set(&mut ws, 0, "adsoyad", text("Merhaba \u{10d0}\u{10d1}"));
    shot(&ws, 0, true);
    assert!(!ws.field_store.temp.borrow()[&key].missing_glyphs());
    set(&mut ws, 0, "adsoyad", text("x\u{E000}"));
    shot(&ws, 0, true);
    assert!(ws.field_store.temp.borrow()[&key].missing_glyphs());
    // Değer düzelince bildirim de söner (yapışkan değil).
    set(&mut ws, 0, "adsoyad", text("x"));
    shot(&ws, 0, true);
    assert!(!ws.field_store.temp.borrow()[&key].missing_glyphs());
}

#[test]
fn render_long_values_stay_inside_the_box() {
    let mut ws = forms();
    let (f, m) = (field(&mut ws, 0, "adsoyad"), field(&mut ws, 0, "aciklama"));
    let before = shot(&ws, 0, true);
    set(&mut ws, 0, "adsoyad", text(&"Çağlar Şükrü ".repeat(12)));
    set(&mut ws, 0, "aciklama", text(&"Bu bir deneme satırıdır, kutuya sığmalı ve sözcüklerden bölünmeli. ".repeat(8)));
    let shown = shot(&ws, 0, true);
    // Kutunun hemen dışında (halka) mürekkep artmadı.
    for r in [f.rect, m.rect] {
        let outside = crate::RectPt { x: r.x - 3., y: r.y - 3., w: r.w + 6., h: r.h + 6. };
        let ring = |s: &Shot| s.dark(outside, 0.) - s.dark(r, 0.);
        assert_eq!(ring(&shown), ring(&before), "ink stays inside {r:?}");
    }
    assert!(shown.dark(f.rect, 3.) > 0 && shown.dark(m.rect, 3.) > 300, "{} {}", shown.dark(f.rect, 3.), shown.dark(m.rect, 3.));
}

#[test]
fn render_untouched_page_uses_direct_path() {
    let mut ws = forms();
    let before = temp_pages();
    let a = shot(&ws, 0, true);
    let b = shot(&ws, 1, false);
    assert_eq!(temp_pages(), before, "no temp page for an untouched form");
    // Değişen ad yalnız kendi sayfalarında geçici sayfa kurar; adın geçmediği (örn. formsuz) belgeler doğrudan çizilir.
    let report = Workspace::open(fixture("report.pdf"), None).unwrap();
    shot(&report, 0, true);
    assert_eq!(temp_pages(), before);
    set(&mut ws, 0, "kabul", toggle("Yes"));
    shot(&ws, 0, true);
    assert_eq!(temp_pages(), before + 1, "changed page builds one temp page");
    // `kabul` ikinci sayfada geçmez: o sayfa doğrudan çizilir ve özgün görüntüyle aynıdır.
    assert_eq!(shot(&ws, 1, false).samples, b.samples);
    assert_eq!(temp_pages(), before + 1);
    assert_ne!(shot(&ws, 0, true).samples, a.samples);
    // Aynı sayfa yeniden çizilince (başka alan değişse bile) geçici belge yeniden kurulmaz.
    set(&mut ws, 0, "adsoyad", text("Ayşe"));
    shot(&ws, 0, true);
    set(&mut ws, 0, "aciklama", text("Bir\niki"));
    shot(&ws, 0, true);
    assert_eq!(temp_pages(), before + 1, "same page: the cached temp page is reused");
    // `adsoyad` ikinci sayfada da geçer: o sayfa kendi geçici belgesini kurar.
    shot(&ws, 1, false);
    assert_eq!(temp_pages(), before + 2);
}

#[test]
fn render_changed_page_is_cached_and_revert_rebuilds_the_original() {
    let mut ws = forms();
    let a = shot(&ws, 0, true);
    set(&mut ws, 0, "adsoyad", text("Ayşe"));
    shot(&ws, 0, true);
    let built = temp_pages();
    set(&mut ws, 0, "aciklama", text("Merhaba"));
    shot(&ws, 0, true);
    set(&mut ws, 0, "kabul", toggle("Yes"));
    shot(&ws, 0, true);
    assert_eq!(temp_pages(), built, "later changes reuse the cached temp page");
    // Tümünü geri al: özgün görüntü (önbellekteki sayfa baştan kurulur, doğrudan çizime dönülür).
    ws.undo().unwrap();
    ws.undo().unwrap();
    ws.undo().unwrap();
    assert_eq!(shot(&ws, 0, true).samples, a.samples);
    ws.redo().unwrap();
    assert!(shot(&ws, 0, true).dark(field(&mut ws, 0, "adsoyad").rect, 3.) > 20);
}

#[test]
fn render_field_values_and_marks_together() {
    let mut ws = forms();
    set(&mut ws, 0, "adsoyad", text("Ayşe Yılmaz"));
    ws.apply_mark(0, MarkOp::Add(Mark::Note { at: PointPt { x: 300., y: 300. }, text: "n".into(), created: String::new() })).unwrap();
    let f = field(&mut ws, 0, "adsoyad");
    assert!(shot(&ws, 0, true).dark(f.rect, 3.) > 40);
    assert!(shot(&ws, 0, false).dark(f.rect, 3.) > 40);
}

#[test]
fn render_rotated_form_shows_value_in_the_rotated_box() {
    let mut ws = Workspace::open(fixture("forms_rotated.pdf"), None).unwrap();
    let f = ws.fields(0).unwrap().fields.into_iter().find(|f| matches!(f.kind, crate::FieldKind::Text { max_len: None, multiline: false, .. }) && !f.readonly).expect("text field");
    let before = shot(&ws, 0, true);
    ws.set_field(0, f.obj, text("Ayşe")).unwrap();
    let after = shot(&ws, 0, true);
    assert!(after.dark(f.rect, 0.) > before.dark(f.rect, 0.) + 10, "value drawn inside the rotated box");
}

/// Çok sayfalı, xref tablosuz (MuPDF onarır) küçük PDF: her sayfa için kutu sözlüklerinin gövdeleri verilir.
fn raw_pdf(tag: &str, acro: &str, pages: &[Vec<String>]) -> PathBuf {
    raw_pdf_with(tag, acro, pages, &[])
}

/// `extra`: ek nesneler (numara, gövde), örn. alan düğümü ya da görünüm akışı.
fn raw_pdf_with(tag: &str, acro: &str, pages: &[Vec<String>], extra: &[(usize, &str)]) -> PathBuf {
    let n_pages = pages.len();
    let mut next = 3 + 2 * n_pages;
    let mut objects: Vec<(usize, String)> = Vec::new();
    let (mut kids, mut all) = (Vec::new(), Vec::new());
    for (i, widgets) in pages.iter().enumerate() {
        let (page, content) = (3 + 2 * i, 4 + 2 * i);
        let mut refs = Vec::new();
        for body in widgets {
            objects.push((next, format!("<< /Type /Annot /Subtype /Widget /P {page} 0 R /F 4 {body} >>")));
            refs.push(format!("{next} 0 R"));
            next += 1;
        }
        all.extend(refs.clone());
        kids.push(format!("{page} 0 R"));
        objects.push((page, format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents {content} 0 R /Annots [{}] >>", refs.join(" "))));
        objects.push((content, "<< /Length 0 >>\nstream\n\nendstream".into()));
    }
    objects.push((1, format!("<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [{}] {acro} >> >>", all.join(" "))));
    objects.push((2, format!("<< /Type /Pages /Kids [{}] /Count {n_pages} >>", kids.join(" "))));
    objects.extend(extra.iter().map(|(n, body)| (*n, (*body).to_string())));
    objects.sort_by_key(|o| o.0);
    let mut out = String::from("%PDF-1.7\n");
    for (n, body) in &objects {
        out.push_str(&format!("{n} 0 obj\n{body}\nendobj\n"));
    }
    out.push_str(&format!("trailer\n<< /Root 1 0 R /Size 1000 >>\n%%EOF\n"));
    let path = std::env::temp_dir().join(format!("pdfapp_t4_{tag}_{}.pdf", std::process::id()));
    std::fs::write(&path, out).unwrap();
    path
}

fn dirty(ws: &Workspace, key: (u32, u32)) -> bool {
    ws.field_store.draw_failed.borrow().contains(&key)
}

fn note() -> MarkOp {
    MarkOp::Add(Mark::Note { at: PointPt { x: 300., y: 300. }, text: "n".into(), created: String::new() })
}

/// Seçenek düğmesi grubunun `/V`'si alan düğümünde, `/AS` kutularda; kutulara `/V` yazılmaz.
#[test]
fn radio_value_lives_on_the_field_node_and_as_on_the_widgets() {
    let mut ws = forms();
    let radios: Vec<FieldView> = ws.fields(0).unwrap().fields.into_iter().filter(|f| f.name == "cinsiyet").collect();
    ws.set_field(0, radios[1].obj, toggle("E")).unwrap();
    shot(&ws, 0, true);
    let name = |o: Option<mupdf::pdf::PdfObject>| o.map(|o| String::from_utf8_lossy(&o.as_name().unwrap()).into_owned());
    let check = |ws: &Workspace, group: &str, states: [&str; 2]| {
        let cache = ws.field_store.temp.borrow();
        let page = &cache[&(0, 0)];
        let (f0, w0) = page.objects_of(radios[0].obj).unwrap();
        let (_, w1) = page.objects_of(radios[1].obj).unwrap();
        let parent = |w: &mupdf::pdf::PdfObject| w.get_dict("Parent").unwrap().expect("kid has a parent field node").as_indirect().unwrap();
        assert!(parent(&w0) > 0 && parent(&w0) == parent(&w1), "siblings share one field node");
        assert!(f0.get_dict("T").unwrap().is_some() && w0.get_dict("T").unwrap().is_none(), "/T on the field node only");
        assert_eq!(name(f0.get_dict("V").unwrap()).as_deref(), Some(group), "group value on the field node");
        for w in [&w0, &w1] {
            assert!(w.get_dict("V").unwrap().is_none(), "no /V on a kid");
        }
        assert_eq!(name(w0.get_dict("AS").unwrap()).as_deref(), Some(states[0]));
        assert_eq!(name(w1.get_dict("AS").unwrap()).as_deref(), Some(states[1]));
    };
    check(&ws, "E", ["Off", "E"]);
    ws.set_field(0, radios[0].obj, toggle("K")).unwrap();
    shot(&ws, 0, true);
    check(&ws, "K", ["K", "Off"]);
    // Seçim kaldırılınca grup Off olur (sayfa başka bir değişiklikle kirli kalsın: özgün değere dönmek doğrudan çizime düşer).
    set(&mut ws, 0, "adsoyad", text("Ayşe"));
    ws.set_field(0, radios[0].obj, FieldValue::Toggle(None)).unwrap();
    shot(&ws, 0, true);
    check(&ws, "Off", ["Off", "Off"]);
}

#[test]
fn need_appearances_keeps_untouched_values_visible() {
    // `forms_noap.pdf` `/NeedAppearances true` ve hiçbir alanın görünümü yok: bir alanı değiştirmek diğerlerini silmemeli.
    let mut ws = Workspace::open(fixture("forms_noap.pdf"), None).unwrap();
    let fields = ws.fields(0).unwrap().fields;
    let by = |n: &str| fields.iter().find(|f| f.name == n).unwrap().clone();
    let (check, list, line) = (by("onay"), by("liste"), by("yazi"));
    let before = shot(&ws, 0, true);
    assert!(before.dark(check.rect, 1.) > 5 && before.dark(list.rect, 3.) > 20, "the direct path shows them");
    ws.set_field(0, line.obj, text("Başka")).unwrap();
    let after = shot(&ws, 0, true);
    assert!(after.dark(line.rect, 3.) > 20);
    assert!(after.dark(check.rect, 1.) > 5, "untouched checkbox keeps its tick");
    assert!(after.dark(list.rect, 3.) > 20, "untouched list keeps its rows");
    // Aynısı sayfada bir 2A ekleme varken (ekleme yolu).
    ws.apply_mark(0, note()).unwrap();
    let marked = shot(&ws, 0, false);
    assert!(marked.dark(check.rect, 1.) > 5 && marked.dark(list.rect, 3.) > 20 && marked.dark(line.rect, 3.) > 20);
}

#[test]
fn one_bad_widget_does_not_blank_the_page() {
    let mut ws = forms();
    let (a, b, c) = (field(&mut ws, 0, "adsoyad"), field(&mut ws, 0, "aciklama"), field(&mut ws, 0, "posta"));
    for (f, v) in [(&a, "Ayşe Yılmaz"), (&b, "Bir iki üç"), (&c, "34000")] {
        ws.set_field(0, f.obj, text(v)).unwrap();
    }
    // Aktarımı bozuk bir kutu: yalnız o atlanır.
    crate::render::FAIL_GRAFT.with(|g| g.set(b.obj));
    let shown = shot(&ws, 0, true);
    crate::render::FAIL_GRAFT.with(|g| g.set(0));
    assert!(shown.dark(a.rect, 3.) > 20 && shown.dark(c.rect, 3.) > 10, "the other widgets are drawn");
    assert_eq!(shown.dark(b.rect, 3.), 0, "the bad one is skipped");
    assert!(dirty(&ws, (0, 0)), "a graft failure is a field failure (persistent path)");
    // Ekleme yolunda da: alan hatası sayılır, ekleme hatası değil.
    let mut ws = forms();
    for (f, v) in [(&a, "Ayşe Yılmaz"), (&b, "Bir iki üç"), (&c, "34000")] {
        ws.set_field(0, f.obj, text(v)).unwrap();
    }
    ws.apply_mark(0, note()).unwrap();
    crate::render::FAIL_GRAFT.with(|g| g.set(b.obj));
    let shown = shot(&ws, 0, false);
    crate::render::FAIL_GRAFT.with(|g| g.set(0));
    assert!(shown.dark(a.rect, 3.) > 20 && shown.dark(c.rect, 3.) > 10 && shown.dark(b.rect, 3.) == 0);
    assert!(dirty(&ws, (0, 0)), "a graft failure is a field failure (marked path)");
    assert!(!ws.mark_store.draw_failed.borrow().contains(&(0, 0)), "not a mark failure");
    // Yazımı bozuk bir kutu: yazılamayan uygulandı sayılmaz, ayrı bildirilir ve düzelince yeniden denenir.
    let mut ws = forms();
    for (f, v) in [(&a, "Ayşe Yılmaz"), (&b, "Bir iki üç"), (&c, "34000")] {
        ws.set_field(0, f.obj, text(v)).unwrap();
    }
    crate::fields_write::FAIL_WRITE.with(|g| g.set(b.obj));
    let shown = shot(&ws, 0, true);
    assert!(shown.dark(a.rect, 3.) > 20 && shown.dark(c.rect, 3.) > 10);
    assert_eq!(shown.dark(b.rect, 3.), 0);
    assert!(dirty(&ws, (0, 0)), "reported");
    assert!(!ws.mark_store.draw_failed.borrow().contains(&(0, 0)), "not as a mark failure");
    crate::fields_write::FAIL_WRITE.with(|g| g.set(0));
    assert!(shot(&ws, 0, true).dark(b.rect, 3.) > 20, "retried without any new change");
    assert!(!dirty(&ws, (0, 0)));
    // Aynı hata ekleme yolunda da ekleme hatası sayılmaz.
    ws.apply_mark(0, note()).unwrap();
    ws.set_field(0, c.obj, text("06000")).unwrap();
    crate::fields_write::FAIL_WRITE.with(|g| g.set(c.obj));
    shot(&ws, 0, false);
    crate::fields_write::FAIL_WRITE.with(|g| g.set(0));
    assert!(dirty(&ws, (0, 0)));
    assert!(!ws.mark_store.draw_failed.borrow().contains(&(0, 0)));
}

#[test]
fn marks_and_field_values_reuse_generated_appearances() {
    let mut ws = forms();
    set(&mut ws, 0, "adsoyad", text("Ayşe Yılmaz"));
    set(&mut ws, 0, "aciklama", text("Bir\niki"));
    ws.apply_mark(0, note()).unwrap();
    let builds = || crate::fields_write::AP_BUILDS.with(std::cell::Cell::get);
    let start = builds();
    shot(&ws, 0, false);
    assert_eq!(builds(), start + 2, "first marked render generates the two appearances");
    shot(&ws, 0, false);
    shot(&ws, 0, true);
    assert_eq!(builds(), start + 2, "later marked renders reuse them");
    set(&mut ws, 0, "posta", text("34000"));
    shot(&ws, 0, false);
    assert_eq!(builds(), start + 3, "only the changed field is generated");
}

#[test]
fn temp_pages_are_evicted_least_recently_used_and_dropped_with_their_pages() {
    let pages: Vec<Vec<String>> = (0..6).map(|_| vec!["/FT /Tx /T (f) /Rect [72 600 300 620] /DA (/Helv 12 Tf 0 g)".to_string()]).collect();
    let path = raw_pdf("lru", "", &pages);
    let mut ws = Workspace::open(path.clone(), None).unwrap();
    let f = field(&mut ws, 0, "f");
    ws.set_field(0, f.obj, text("Ayşe")).unwrap();
    let before = temp_pages();
    for i in 0..4 {
        shot(&ws, i, true);
    }
    assert_eq!(temp_pages(), before + 4);
    shot(&ws, 0, true);
    assert_eq!(temp_pages(), before + 4, "page 0 is still cached");
    shot(&ws, 4, true);
    assert_eq!(temp_pages(), before + 5);
    assert_eq!(ws.field_store.temp.borrow().len(), 4);
    shot(&ws, 0, true);
    assert_eq!(temp_pages(), before + 5, "the current page 0 was kept, not cleared with the rest");
    shot(&ws, 1, true);
    assert_eq!(temp_pages(), before + 6, "least recently used page 1 was evicted");
    // Hiç yüklenmemiş sayfa alan listesini her çizimde değil, bir kez okur.
    assert!(ws.field_store.unloaded.borrow().contains_key(&(0, 3)));
    // Sayfa silinince (sayfa işlemi) geçici belgesi de düşer.
    let kept: Vec<crate::PageRef> = (1..6).map(|i| ws.page_ref(i).unwrap()).collect();
    ws.apply(kept).unwrap();
    assert!(ws.field_store.temp.borrow().keys().all(|k| k.1 != 0));
    let _ = std::fs::remove_file(path);
}

#[test]
fn field_values_still_draw_when_the_index_failed() {
    let mut ws = forms();
    let f = set(&mut ws, 0, "adsoyad", text("Ayşe Yılmaz"));
    // Dizin kurulamayınca boş dizin kalır; düzenlenen sayfa yüklü alanlarından bulunur.
    ws.field_store.index.insert(0, crate::fields::FieldIndex::default());
    assert!(shot(&ws, 0, true).dark(f.rect, 3.) > 40);
    // Sayfa anahtarı geri almada da değişir (görüntüleyici ve küçük resim önbellekleri bayat kalmasın).
    let edited = ws.info().keys[0].clone();
    let undone = ws.undo().unwrap().keys[0].clone();
    assert_ne!(edited, undone, "undo changes the page key");
    assert_ne!(ws.redo().unwrap().keys[0], undone, "redo changes it again");
}

#[test]
fn regenerating_an_appearance_does_not_grow_the_temp_document() {
    let mut ws = forms();
    set(&mut ws, 0, "adsoyad", text("Ayşe 0"));
    shot(&ws, 0, true);
    let start = ws.field_store.temp.borrow()[&(0, 0)].object_count();
    for n in 1..40 {
        set(&mut ws, 0, "adsoyad", text(&format!("Ayşe Çağlar {n}")));
        shot(&ws, 0, true);
    }
    assert_eq!(ws.field_store.temp.borrow()[&(0, 0)].object_count(), start, "the same stream is rewritten");
}

#[test]
fn render_rotated_widget_follows_mk_rotation() {
    // 200 x 20 kutu, `/MK /R 90`: yazı dikey akar. Döndürme yoksa yatay yazı ~45 px yayılırdı.
    let path = raw_pdf("mkr", "", &[vec!["/FT /Tx /T (d) /Rect [72 600 272 620] /MK << /R 90 >> /DA (/Helv 12 Tf 0 g)".into()]]);
    let mut ws = Workspace::open(path.clone(), None).unwrap();
    let f = field(&mut ws, 0, "d");
    ws.set_field(0, f.obj, text("Merhaba")).unwrap();
    let shown = shot(&ws, 0, true);
    let (lo, hi) = shown.dark_span(f.rect, 0.).expect("ink");
    assert!(hi - lo < 20, "vertical text is narrow: {}", hi - lo);
    assert!(shown.dark(f.rect, 0.) > 10);
    let _ = std::fs::remove_file(path);
}

#[test]
fn need_appearances_marks_only_keeps_values_visible() {
    // Hiçbir alan değişmedi, yalnız sayfaya 2A eklemesi var: geçici kopya bayrağı taşımaz, görünümleri biz üretmeliyiz.
    let mut ws = Workspace::open(fixture("forms_noap.pdf"), None).unwrap();
    let fields = ws.fields(0).unwrap().fields;
    let by = |n: &str| fields.iter().find(|f| f.name == n).unwrap().clone();
    let (check, list, line) = (by("onay"), by("liste"), by("yazi"));
    ws.apply_mark(0, note()).unwrap();
    let marked = shot(&ws, 0, false);
    assert!(marked.dark(check.rect, 1.) > 5, "tick");
    assert!(marked.dark(list.rect, 3.) > 20, "list rows");
    assert!(marked.dark(line.rect, 3.) > 20, "text");
    // Dosyadaki görünüm bayat (boş akış) ve `/NeedAppearances` var: yalnız ekleme eklenince de güncel değer çizilir.
    let stale = "<< /Type /XObject /Subtype /Form /BBox [0 0 228 20] /Length 0 >>
stream

endstream";
    let path = raw_pdf_with(
        "stale_text",
        "/NeedAppearances true /DA (/Helv 0 Tf 0 g)",
        &[vec!["/FT /Tx /T (t) /V (Merhaba Dunya) /Rect [72 600 300 620] /DA (/Helv 12 Tf 0 g) /AP << /N 900 0 R >>".into()]],
        &[(900, stale)],
    );
    let mut ws = Workspace::open(path.clone(), None).unwrap();
    let t = field(&mut ws, 0, "t");
    ws.apply_mark(0, note()).unwrap();
    assert!(shot(&ws, 0, false).dark(t.rect, 3.) > 20, "stale appearance replaced on a marks-only page");
    let _ = std::fs::remove_file(path);
}

#[test]
fn need_appearances_replaces_stale_toggle_streams() {
    // Dosyadaki onay kutusu görünümü bayat (boş akış); `/NeedAppearances` iken başka bir alan değişince bizimki çizilir.
    let stale = "<< /Type /XObject /Subtype /Form /BBox [0 0 18 18] /Length 0 >>\nstream\n\nendstream";
    let path = raw_pdf_with(
        "stale",
        "/NeedAppearances true /DA (/Helv 0 Tf 0 g)",
        &[vec![
            "/FT /Btn /T (c) /V /Yes /AS /Yes /Rect [72 560 90 578] /AP << /N << /Yes 900 0 R /Off 900 0 R >> >>".into(),
            "/FT /Tx /T (t) /Rect [72 600 300 620] /DA (/Helv 12 Tf 0 g)".into(),
        ]],
        &[(900, stale)],
    );
    let mut ws = Workspace::open(path.clone(), None).unwrap();
    let (check, line) = (field(&mut ws, 0, "c"), field(&mut ws, 0, "t"));
    ws.set_field(0, line.obj, text("x")).unwrap();
    assert!(shot(&ws, 0, true).dark(check.rect, 1.) > 5, "our tick replaces the stale stream");
    let _ = std::fs::remove_file(path);
}

#[test]
fn split_page_radio_group_keeps_the_group_value() {
    // Grup değeri `/B` ve seçili kutu 2. sayfada; 1. sayfa çizilirken alan düğümüne `/V /Off` yazılmamalı.
    let stream = "<< /Type /XObject /Subtype /Form /BBox [0 0 18 18] /Length 0 >>\nstream\n\nendstream";
    let path = raw_pdf_with(
        "split",
        "/NeedAppearances true /DA (/Helv 0 Tf 0 g)",
        &[
            vec![
                "/Parent 900 0 R /Rect [72 500 90 518] /AS /Off /AP << /N << /A 901 0 R /Off 901 0 R >> >>".into(),
                "/FT /Tx /T (t) /Rect [72 600 300 620] /DA (/Helv 12 Tf 0 g)".into(),
            ],
            vec!["/Parent 900 0 R /Rect [72 500 90 518] /AS /B /AP << /N << /B 901 0 R /Off 901 0 R >> >>".into()],
        ],
        &[(900, "<< /T (g) /FT /Btn /Ff 32768 /Kids [7 0 R 9 0 R] /V /B >>"), (901, stream)],
    );
    let mut ws = Workspace::open(path.clone(), None).unwrap();
    let fields = ws.fields(0).unwrap().fields;
    let (radio, line) = (fields.iter().find(|f| f.name == "g").unwrap().clone(), fields.iter().find(|f| f.name == "t").unwrap().clone());
    ws.set_field(0, line.obj, text("x")).unwrap();
    shot(&ws, 0, true);
    let cache = ws.field_store.temp.borrow();
    let (field_node, kid) = cache[&(0, 0)].objects_of(radio.obj).unwrap();
    let name = |o: Option<mupdf::pdf::PdfObject>| o.map(|o| String::from_utf8_lossy(&o.as_name().unwrap()).into_owned());
    assert_eq!(name(field_node.get_dict("V").unwrap()).as_deref(), Some("B"), "group value from the field, not from this page's widgets");
    assert_eq!(name(kid.get_dict("AS").unwrap()).as_deref(), Some("Off"));
    drop(cache);
    let _ = std::fs::remove_file(path);
}

#[test]
fn noap_toggles_keep_their_border_and_are_cached_on_marked_pages() {
    let path = raw_pdf("border", "", &[vec!["/FT /Btn /T (c) /Rect [72 560 90 578] /MK << /BC [0 0 0] >> /BS << /W 2 >>".into()]]);
    let mut ws = Workspace::open(path.clone(), None).unwrap();
    let check = field(&mut ws, 0, "c");
    let edge = |s: &Shot| s.px(check.rect.x as usize + 1, (check.rect.y + check.rect.h / 2.) as usize).iter().all(|c| *c < 110);
    let builds = || crate::fields_write::AP_BUILDS.with(std::cell::Cell::get);
    let start = builds();
    ws.set_field(0, check.obj, toggle("Yes")).unwrap();
    assert!(edge(&shot(&ws, 0, true)), "outline drawn with the on state");
    ws.apply_mark(0, note()).unwrap();
    assert!(edge(&shot(&ws, 0, false)));
    shot(&ws, 0, false);
    assert_eq!(builds(), start + 1, "the toggle appearance is generated once, then reused on marked redraws");
    let _ = std::fs::remove_file(path);
}

#[test]
fn restoring_the_last_changed_field_drops_the_temp_page_at_once() {
    let mut ws = forms();
    let f = set(&mut ws, 0, "adsoyad", text("Ayşe"));
    shot(&ws, 0, true);
    assert!(ws.field_store.temp.borrow().contains_key(&(0, 0)));
    ws.set_field(0, f.obj, text("")).unwrap();
    assert!(!ws.field_store.temp.borrow().contains_key(&(0, 0)), "dropped without waiting for another draw");
}

#[test]
fn rotating_a_changed_page_drops_its_temp_page() {
    let mut ws = forms();
    set(&mut ws, 0, "adsoyad", text("Ayşe"));
    shot(&ws, 0, true);
    assert!(ws.field_store.temp.borrow().contains_key(&(0, 0)));
    let mut list: Vec<crate::PageRef> = (0..2).map(|i| ws.page_ref(i).unwrap()).collect();
    list[0].rotation = 90;
    ws.apply(list).unwrap();
    assert!(!ws.field_store.temp.borrow().contains_key(&(0, 0)), "page version changed");
}

/// Üç kutulu seçenek grubu: 1. sayfada A (+ yazı alanı t), 2. sayfada B ve C; grup değeri `/B`.
fn split_radio_pdf(tag: &str) -> PathBuf {
    let stream = "<< /Type /XObject /Subtype /Form /BBox [0 0 18 18] /Length 0 >>\nstream\n\nendstream";
    raw_pdf_with(
        tag,
        "/NeedAppearances true /DA (/Helv 0 Tf 0 g)",
        &[
            vec![
                "/Parent 900 0 R /Rect [72 500 90 518] /AS /Off /AP << /N << /A 901 0 R /Off 901 0 R >> >>".into(),
                "/FT /Tx /T (t) /Rect [72 600 300 620] /DA (/Helv 12 Tf 0 g)".into(),
            ],
            vec![
                "/Parent 900 0 R /Rect [72 500 90 518] /AS /B /AP << /N << /B 901 0 R /Off 901 0 R >> >>".into(),
                "/Parent 900 0 R /Rect [120 500 138 518] /AS /Off /AP << /N << /C 901 0 R /Off 901 0 R >> >>".into(),
            ],
        ],
        &[(900, "<< /T (g) /FT /Btn /Ff 32768 /Kids [7 0 R 9 0 R 10 0 R] /V /B >>"), (901, stream)],
    )
}

#[test]
fn group_value_comes_from_the_field_even_without_an_index() {
    let path = split_radio_pdf("grp_noindex");
    let mut ws = Workspace::open(path.clone(), None).unwrap();
    ws.apply_mark(0, note()).unwrap();
    assert!(ws.field_store.index.is_empty(), "no field index was built");
    let shown = ws.changed_field_items((0, 0), true);
    assert_eq!(shown.groups.get(&("g".to_string(), 2)), Some(&Some("B".to_string())), "from the field node /V, not from this page's widgets");
    let _ = std::fs::remove_file(path);
}

#[test]
fn group_change_on_other_pages_refreshes_the_cached_page() {
    let path = split_radio_pdf("grp_cache");
    let mut ws = Workspace::open(path.clone(), None).unwrap();
    let line = field(&mut ws, 0, "t");
    let radio = field(&mut ws, 0, "g");
    ws.set_field(0, line.obj, text("x")).unwrap();
    shot(&ws, 0, true);
    let name = |o: Option<mupdf::pdf::PdfObject>| o.map(|o| String::from_utf8_lossy(&o.as_name().unwrap()).into_owned());
    let group = |ws: &Workspace| name(ws.field_store.temp.borrow()[&(0, 0)].objects_of(radio.obj).unwrap().0.get_dict("V").unwrap());
    assert_eq!(group(&ws).as_deref(), Some("B"));
    let c = ws.fields(1).unwrap().fields.into_iter().find(|f| matches!(&f.kind, crate::FieldKind::Radio { on, .. } if on == "C")).unwrap();
    ws.set_field(1, c.obj, toggle("C")).unwrap();
    shot(&ws, 0, true);
    assert_eq!(group(&ws).as_deref(), Some("C"), "the page-0 kids did not change, the group did");
    let _ = std::fs::remove_file(path);
}

#[test]
fn failed_index_treats_every_page_as_affected() {
    let pages: Vec<Vec<String>> = (0..6).map(|_| vec!["/FT /Tx /T (f) /Rect [72 600 300 620] /DA (/Helv 12 Tf 0 g)".to_string()]).collect();
    let path = raw_pdf("noindex", "", &pages);
    let mut ws = Workspace::open(path.clone(), None).unwrap();
    let before = ws.info();
    assert!(!before.has_marks);
    ws.field_store.index.insert(0, crate::fields::FieldIndex::default());
    let f = field(&mut ws, 0, "f");
    ws.set_field(0, f.obj, text("Ayşe Yılmaz Çağlar")).unwrap();
    let after = ws.info();
    assert!(after.has_marks, "a pending field edit is reported");
    assert!(after.keys.iter().zip(&before.keys).all(|(a, b)| a != b), "every page key changed, even never-opened pages");
    assert!(shot(&ws, 3, true).dark(f.rect, 3.) > 20, "an unopened page with the same name draws the new value");
    let _ = std::fs::remove_file(path);
}

#[test]
fn widget_graft_failure_is_a_field_failure_even_when_not_written() {
    let mut ws = forms();
    set(&mut ws, 0, "adsoyad", text("Ayşe"));
    let untouched = field(&mut ws, 0, "posta");
    ws.apply_mark(0, note()).unwrap();
    crate::render::FAIL_GRAFT.with(|g| g.set(untouched.obj));
    shot(&ws, 0, false);
    crate::render::FAIL_GRAFT.with(|g| g.set(0));
    assert!(!ws.mark_store.draw_failed.borrow().contains(&(0, 0)), "a widget is not a mark");
    assert!(dirty(&ws, (0, 0)));
}

#[test]
fn undo_to_a_pending_value_renders_it() {
    let mut ws = forms();
    let f = set(&mut ws, 0, "adsoyad", text("Ayşe"));
    let a = shot(&ws, 0, true);
    set(&mut ws, 0, "adsoyad", text("Zeynep Kaya Çelik"));
    let b = shot(&ws, 0, true);
    assert_ne!(a.samples, b.samples);
    ws.undo().unwrap();
    assert_eq!(shot(&ws, 0, true).samples, a.samples, "back to the pending value A, not the original and not B");
    assert!(shot(&ws, 0, true).dark(f.rect, 3.) > 10);
}

#[test]
fn two_copies_of_a_page_render_correctly_after_one_is_rotated() {
    let mut ws = forms();
    set(&mut ws, 0, "adsoyad", text("Ayşe Yılmaz"));
    let mut list: Vec<crate::PageRef> = vec![ws.page_ref(0).unwrap(), ws.page_ref(0).unwrap()];
    list[1].rotation = 90;
    ws.apply(list).unwrap();
    let (a, b) = (field(&mut ws, 0, "adsoyad"), field(&mut ws, 1, "adsoyad"));
    assert!(shot(&ws, 0, true).dark(a.rect, 3.) > 40);
    assert!(shot(&ws, 1, true).dark(b.rect, 0.) > 40, "the rotated copy shows the value in its rotated box");
    assert!(shot(&ws, 0, true).dark(a.rect, 3.) > 40, "and the unrotated copy still does");
}

#[test]
fn direct_path_does_not_read_the_catalog_for_need_appearances() {
    let mut ws = forms();
    let probes = || crate::fields_write::NEED_PROBES.with(std::cell::Cell::get);
    let start = probes();
    shot(&ws, 0, true);
    shot(&ws, 1, false);
    assert_eq!(probes(), start, "no pending values and no marks: the file is not probed");
    set(&mut ws, 0, "adsoyad", text("Ayşe"));
    shot(&ws, 0, true);
    shot(&ws, 0, true);
    shot(&ws, 1, true);
    assert!(probes() <= start + 1, "read once per source: {}", probes() - start);
}

#[test]
fn multiline_values_treat_cr_lf_and_crlf_as_one_break() {
    let render = |value: &str| {
        let mut ws = forms();
        set(&mut ws, 0, "aciklama", text(value));
        shot(&ws, 0, true).samples
    };
    let lf = render("Alpha\nBravo");
    assert_eq!(render("Alpha\rBravo"), lf);
    assert_eq!(render("Alpha\r\nBravo"), lf);
    assert_ne!(lf, render("AlphaBravo"));
}

#[test]
#[ignore = "sürüm derlemesinde alan yeniden çizim süresini ölçer"]
fn render_field_overhead_under_100ms() {
    let measure = |ws: &Workspace| {
        let page = ws.page_ref(0).unwrap();
        let start = Instant::now();
        let (list, ctm, _) = ws.display_list(page, 1.5, true).unwrap();
        let pix = list.to_pixmap(&ctm, &Colorspace::device_rgb(), false).unwrap();
        std::hint::black_box(pix.samples().len());
        start.elapsed().as_secs_f64() * 1000.
    };
    let median = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    let mut worst = 0f64;
    for (label, name) in [("forms.pdf", "forms.pdf"), ("forms_200.pdf", "forms_200.pdf")] {
        let mut ws = Workspace::open(fixture(name), None).unwrap();
        let plain = median((0..9).map(|_| measure(&ws)).collect());
        let fields: Vec<FieldView> = ws.fields(0).unwrap().fields.into_iter().filter(|f| matches!(f.kind, crate::FieldKind::Text { max_len: None, multiline: false, .. }) && !f.readonly).collect();
        // Tek alan, soğuk: geçici sayfa kurulur + bir görünüm.
        ws.set_field(0, fields[0].obj, text("Ağ İş Çağlar Şükrü")).unwrap();
        let cold_one = measure(&ws);
        // Sonra tek alan daha: önbellekli.
        let mut warm = Vec::new();
        for n in 0..9 {
            ws.set_field(0, fields[n % fields.len()].obj, text(&format!("Ağ İş {n} değer"))).unwrap();
            warm.push(measure(&ws));
        }
        let warm = median(warm);
        println!("{label}: direct {plain:.1} ms; 1 changed, cold {cold_one:.1} ms; next single change (cached) {warm:.1} ms; text fields {}", fields.len());
        worst = worst.max(warm);
        if name == "forms_200.pdf" {
            // 200 alanın hepsi birden (soğuk) ve ardından bir tane daha.
            let mut ws = Workspace::open(fixture(name), None).unwrap();
            let all: Vec<FieldView> = ws.fields(0).unwrap().fields.into_iter().filter(|f| !f.readonly && matches!(f.kind, crate::FieldKind::Text { max_len: None, multiline: false, .. })).collect();
            for (n, f) in all.iter().enumerate() {
                ws.set_field(0, f.obj, text(&format!("Ğüşıöç İ {n}"))).unwrap();
            }
            let cold_all = measure(&ws);
            // Ölçülen çizim gerçekten 200 değeri de gösteriyor.
            let drawn = shot(&ws, 0, true);
            assert!(all.iter().all(|f| drawn.dark(f.rect, 1.) > 0), "every field shows ink");
            ws.set_field(0, all[0].obj, text("Başka değer ğ")).unwrap();
            let next = measure(&ws);
            println!("{label}: all {} changed, cold {cold_all:.1} ms; then one more {next:.1} ms", all.len());
            worst = worst.max(next);
        }
    }
    // 200 değişmiş alan + sayfada 2A eklemesi: bir alan daha değişince yeniden çizim (görünümler önbellekten).
    let mut ws = Workspace::open(fixture("forms_200.pdf"), None).unwrap();
    let all: Vec<FieldView> = ws.fields(0).unwrap().fields.into_iter().filter(|f| !f.readonly && matches!(f.kind, crate::FieldKind::Text { max_len: None, multiline: false, .. })).collect();
    for (n, f) in all.iter().enumerate() {
        ws.set_field(0, f.obj, text(&format!("Ğüşıöç İ {n}"))).unwrap();
    }
    ws.apply_mark(0, note()).unwrap();
    let cold_marked = measure(&ws);
    let mut next = Vec::new();
    for (n, f) in all.iter().take(5).enumerate() {
        ws.set_field(0, f.obj, text(&format!("Başka {n} ğ"))).unwrap();
        next.push(measure(&ws));
    }
    let next = median(next);
    println!("forms_200 + mark: 200 changed, cold {cold_marked:.1} ms; then one more (cached appearances) {next:.1} ms");
    worst = worst.max(next);
    assert!(worst < 100., "worst cached single-change redraw {worst:.1} ms");
}
