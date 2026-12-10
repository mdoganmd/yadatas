//! Belgeden form alanı okuma. Alanlara nesne numarasıyla (`xref`) gidilir: `PdfObject::clone()` derin kopya aldığı için
//! tutamak saklanmaz. Kalıtımlı anahtarlar ve `/Kids` gezintisi derinlik 32 ve döngü denetimiyle sınırlıdır.
use crate::fields::{class, order_choice, toggle_of, ChoiceOption, FieldIndex, FieldKind, FieldValue, FieldView, FormInfo, Stored};
use crate::{CoreError, Document, RectPt};
use mupdf::pdf::{FieldFlags, PdfDocument, PdfObject, PdfPage};
use std::collections::{HashMap, HashSet};

type R<T> = Result<T, mupdf::Error>;

const MAX_DEPTH: usize = 32;
const MAX_OPTIONS: usize = 5_000;
const MAX_NODES: usize = 200_000;
/// Açıklama bayrağı `NoRotate` (bit 5).
const NO_ROTATE: i32 = 16;

#[cfg(test)]
thread_local! {
    /// Yalnız testler: bu modülün yüklediği ya da aradığı sayfa sayısı (`read_page` ve dizin kurulumu).
    pub(crate) static PAGE_LOADS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Sayfa yükleme ve arama yolları yalnız bunlardır (testler sayar).
fn load_page(doc: &Document, index: u32) -> Result<PdfPage, mupdf::Error> {
    #[cfg(test)]
    PAGE_LOADS.with(|c| c.set(c.get() + 1));
    doc.inner.load_page(index as i32).and_then(PdfPage::try_from)
}

fn find_page(pdf: &PdfDocument, index: u32) -> R<PdfObject> {
    #[cfg(test)]
    PAGE_LOADS.with(|c| c.set(c.get() + 1));
    pdf.find_page(index as i32)
}

/// Alan düğümlerinin `/Kids` ağaçlarının döngü denetimi (sonuçlar okuma boyunca saklanır).
#[derive(Default)]
struct Trees {
    /// Döngüsüz bulunan düğüm → altındaki ağacın yüksekliği (önbellekten alınırken derinlik sınırı da tutmalı).
    good: HashMap<i32, usize>,
    bad: HashSet<i32>,
    budget: usize,
}

impl Trees {
    /// `root`tan inen `/Kids` ağacında döngü, 32'yi aşan derinlik ya da aşırı büyüklük yoksa true.
    fn ok(&mut self, doc: &PdfDocument, root: i32) -> bool {
        if self.good.contains_key(&root) {
            return true;
        }
        if self.bad.contains(&root) {
            return false;
        }
        self.budget = MAX_NODES;
        let ok = self.walk(doc, root, 0, &mut HashSet::new()).is_some();
        if !ok {
            self.bad.insert(root);
        }
        ok
    }

    /// Ağaç geçerliyse `x`in altındaki yüksekliği döndürür.
    fn walk(&mut self, doc: &PdfDocument, x: i32, depth: usize, path: &mut HashSet<i32>) -> Option<usize> {
        if x <= 0 {
            return Some(0);
        }
        if depth > MAX_DEPTH {
            return None;
        }
        // Önbellekteki düğüm, alt ağacıyla birlikte sınırın içinde kalıyorsa kabul edilir.
        if let Some(&h) = self.good.get(&x) {
            return (depth + h <= MAX_DEPTH).then_some(h);
        }
        if self.budget == 0 || !path.insert(x) {
            return None;
        }
        self.budget -= 1;
        let kids: Vec<i32> = object(doc, x)
            .ok()
            .and_then(|n| n.get_dict("Kids").ok().flatten())
            .filter(|k| k.is_array().unwrap_or(false))
            .map(|k| k.array_iter().into_iter().flatten().flatten().filter_map(|k| k.as_indirect().ok()).collect())
            .unwrap_or_default();
        let mut height = 0;
        for k in kids {
            height = height.max(self.walk(doc, k, depth + 1, path)? + 1);
        }
        path.remove(&x);
        self.good.insert(x, height);
        Some(height)
    }
}

pub(crate) struct PageFields {
    pub fields: Vec<FieldView>,
    pub skipped: bool,
}

fn invalid() -> mupdf::Error {
    mupdf::Error::InvalidArgument("invalid field".into())
}

fn pdf_of(doc: &Document) -> Result<PdfDocument, CoreError> {
    PdfDocument::try_from(doc.inner.clone()).map_err(|_| CoreError::Corrupt)
}

fn object(doc: &PdfDocument, xref: i32) -> R<PdfObject> {
    doc.xref_object(xref)?.ok_or_else(invalid)
}

fn name_of(obj: &PdfObject) -> Option<String> {
    obj.is_name().ok().filter(|&n| n).and_then(|_| obj.as_name().ok()).map(|b| String::from_utf8_lossy(&b).into_owned())
}

fn is_widget(obj: &PdfObject) -> bool {
    obj.get_dict("Subtype").ok().flatten().and_then(|s| name_of(&s)).as_deref() == Some("Widget")
}

fn int_of(obj: &PdfObject, key: &str) -> Option<i32> {
    obj.get_dict_inheritable(key).ok().flatten().and_then(|v| v.as_int().ok())
}

/// `/T` zincirinden tam ad (nokta ile birleşik). Hiç `/T` yoksa, döngü ya da derinlik aşımında hata.
fn full_name(doc: &PdfDocument, xref: i32, trees: &mut Trees) -> R<String> {
    let mut parts = Vec::new();
    let mut seen = HashSet::new();
    let mut cur = xref;
    // Her halka sayılır: `/T`siz uzun bir üst zincir de sınırı aşar.
    for _ in 0..=MAX_DEPTH {
        if !seen.insert(cur) {
            return Err(invalid());
        }
        if !trees.ok(doc, cur) {
            return Err(invalid());
        }
        let node = object(doc, cur)?;
        if let Some(t) = node.get_dict("T")?.filter(|t| t.is_string().unwrap_or(false)) {
            parts.push(t.as_string()?);
        }
        match node.get_dict("Parent")?.and_then(|p| p.as_indirect().ok()).filter(|&p| p > 0) {
            Some(parent) => cur = parent,
            None => {
                if parts.is_empty() {
                    return Err(invalid());
                }
                parts.reverse();
                return Ok(parts.join("."));
            }
        }
    }
    Err(invalid())
}

fn parse_options(obj: &PdfObject) -> Vec<ChoiceOption> {
    let Some(opt) = obj.get_dict_inheritable("Opt").ok().flatten().filter(|o| o.is_array().unwrap_or(false)) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in opt.array_iter().into_iter().flatten().take(MAX_OPTIONS).flatten() {
        if item.is_array().unwrap_or(false) {
            let part = |i| {
                item.get_array(i).ok().flatten().filter(|v| v.is_string().unwrap_or(false)).and_then(|v| v.as_string().ok())
            };
            if let Some(export) = part(0) {
                let label = part(1).unwrap_or_else(|| export.clone());
                out.push(ChoiceOption { export, label });
            }
        } else if let Some(s) = Some(&item).filter(|i| i.is_string().unwrap_or(false)).and_then(|i| i.as_string().ok()) {
            out.push(ChoiceOption { export: s.clone(), label: s });
        }
    }
    out
}

/// `/AP /N` sözlüğünün `Off` dışındaki anahtarları. `/N` akışsa (tek görünüm) açık durum yoktur.
fn appearance_states(obj: &PdfObject) -> Vec<String> {
    let normal = obj.get_dict("AP").ok().flatten().and_then(|ap| ap.get_dict("N").ok().flatten());
    let Some(normal) = normal.filter(|n| n.is_dict().unwrap_or(false) && !n.is_stream().unwrap_or(false)) else {
        return Vec::new();
    };
    normal.dict_iter().into_iter().flatten().flatten().filter_map(|(k, _)| name_of(&k)).filter(|k| k != "Off").collect()
}

/// Değer anahtarı (`/V`, kalıtımlı) ad ya da metin olarak.
fn value_text(obj: &PdfObject) -> Option<String> {
    let v = obj.get_dict_inheritable("V").ok().flatten()?;
    if let Some(name) = name_of(&v) {
        return Some(name);
    }
    if v.is_string().unwrap_or(false) {
        return v.as_string().ok();
    }
    // Metin akışı olarak saklanan `/V`.
    if v.is_stream().unwrap_or(false) {
        return v.read_stream().ok().map(|bytes| decode_text(&bytes));
    }
    None
}

/// PDFDocEncoding'in Latin-1'den ayrılan yerleri: 0x18-0x1F ve 0x80-0xA0 (0x9F ile 0xAD tanımsız).
const PDFDOC_LOW: [char; 8] = ['\u{2D8}', '\u{2C7}', '\u{2C6}', '\u{2D9}', '\u{2DD}', '\u{2DB}', '\u{2DA}', '\u{2DC}'];
const PDFDOC_HIGH: [char; 33] = [
    '\u{2022}', '\u{2020}', '\u{2021}', '\u{2026}', '\u{2014}', '\u{2013}', '\u{192}', '\u{2044}', '\u{2039}', '\u{203A}', '\u{2212}',
    '\u{2030}', '\u{201E}', '\u{201C}', '\u{201D}', '\u{2018}', '\u{2019}', '\u{201A}', '\u{2122}', '\u{FB01}', '\u{FB02}', '\u{141}',
    '\u{152}', '\u{160}', '\u{178}', '\u{17D}', '\u{131}', '\u{142}', '\u{153}', '\u{161}', '\u{17E}', '\u{FFFD}', '\u{20AC}',
];

fn pdfdoc(b: u8) -> char {
    match b {
        0x18..=0x1F => PDFDOC_LOW[usize::from(b - 0x18)],
        0x80..=0xA0 => PDFDOC_HIGH[usize::from(b - 0x80)],
        0xAD => '\u{FFFD}',
        _ => char::from(b),
    }
}

/// PDF metin dizgesi: UTF-16BE ya da UTF-8 imi varsa o, yoksa PDFDocEncoding.
pub(crate) fn decode_text(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let units = rest.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes(*c));
        char::decode_utf16(units).map(|c| c.unwrap_or('\u{FFFD}')).collect()
    } else if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        String::from_utf8_lossy(rest).into_owned()
    } else {
        bytes.iter().map(|&b| pdfdoc(b)).collect()
    }
}

/// Seçenek düğmesinin açık durum adı: görünümden; yoksa `/Opt`'tan kutunun kardeşler içindeki sırasıyla.
fn radio_on(xref: i32, obj: &PdfObject) -> R<String> {
    if let Some(on) = appearance_states(obj).into_iter().next() {
        return Ok(on);
    }
    let position = match obj.get_dict("Parent")?.filter(|p| p.is_dict().unwrap_or(false)) {
        Some(parent) => {
            let kids = parent.get_dict("Kids")?.ok_or_else(invalid)?;
            kids.array_iter()?.position(|k| k.and_then(|k| k.as_indirect()).is_ok_and(|x| x == xref)).ok_or_else(invalid)?
        }
        None => 0,
    };
    let opt = obj.get_dict_inheritable("Opt")?.filter(|o| o.is_array().unwrap_or(false)).ok_or_else(invalid)?;
    let item = opt.get_array(i32::try_from(position).map_err(|_| invalid())?)?.ok_or_else(invalid)?;
    let first = if item.is_array()? { item.get_array(0)?.ok_or_else(invalid)? } else { item };
    if !first.is_string()? {
        return Err(invalid());
    }
    first.as_string()
}

fn checkbox_on(obj: &PdfObject) -> String {
    appearance_states(obj)
        .into_iter()
        .next()
        .or_else(|| value_text(obj).filter(|v| v != "Off" && !v.is_empty()))
        .or_else(|| obj.get_dict("AS").ok().flatten().and_then(|a| name_of(&a)).filter(|v| v != "Off"))
        .unwrap_or_else(|| "Yes".into())
}

/// Alanın türü; tanınmayan ya da okunamayan alan için hata.
fn classify(xref: i32, obj: &PdfObject) -> R<FieldKind> {
    let flags = FieldFlags::from_bits_truncate(int_of(obj, "Ff").unwrap_or(0));
    let ft = obj.get_dict_inheritable("FT")?.and_then(|f| name_of(&f)).ok_or_else(invalid)?;
    let kind = match ft.as_str() {
        "Tx" => FieldKind::Text {
            multiline: flags.contains(FieldFlags::MULTILINE),
            comb: flags.contains(FieldFlags::COMB),
            max_len: int_of(obj, "MaxLen").filter(|&m| m > 0).map(|m| m as u32),
            password: flags.contains(FieldFlags::PASSWORD),
        },
        "Btn" if flags.contains(FieldFlags::PUSHBUTTON) => FieldKind::Button,
        "Btn" if flags.contains(FieldFlags::RADIO) => FieldKind::Radio {
            on: radio_on(xref, obj)?,
            no_toggle_off: flags.contains(FieldFlags::NO_TOGGLE_TO_OFF),
            in_unison: flags.contains(FieldFlags::RADIOS_IN_UNISON),
        },
        "Btn" => FieldKind::Checkbox { on: checkbox_on(obj) },
        "Ch" if flags.contains(FieldFlags::COMBO) => {
            FieldKind::Combo { options: parse_options(obj), editable: flags.contains(FieldFlags::EDIT) }
        }
        "Ch" => FieldKind::List { options: parse_options(obj), multi: flags.contains(FieldFlags::MULTI_SELECT) },
        "Sig" => FieldKind::Signature,
        _ => return Err(invalid()),
    };
    // Boş açık durum adı okunamaz sayılır.
    if let FieldKind::Checkbox { on } | FieldKind::Radio { on, .. } = &kind {
        if on.is_empty() {
            return Err(invalid());
        }
    }
    Ok(kind)
}

fn read_value(obj: &PdfObject, kind: &FieldKind) -> FieldValue {
    match kind {
        FieldKind::Text { .. } => FieldValue::Text(value_text(obj).unwrap_or_default()),
        // Ham durum adı: aynı adlı kutuların açık durumları farklı olabilir; hangi kutunun seçili olduğunu `fields::effective` söyler.
        FieldKind::Checkbox { .. } | FieldKind::Radio { .. } => {
            toggle_of(value_text(obj).or_else(|| obj.get_dict("AS").ok().flatten().and_then(|a| name_of(&a))))
        }
        FieldKind::Combo { options, .. } | FieldKind::List { options, .. } => {
            let mut values = Vec::new();
            if let Some(v) = obj.get_dict_inheritable("V").ok().flatten() {
                if v.is_array().unwrap_or(false) {
                    values.extend(v.array_iter().into_iter().flatten().flatten().filter(|s| s.is_string().unwrap_or(false)).filter_map(|s| s.as_string().ok()));
                } else if v.is_string().unwrap_or(false) {
                    values.extend(v.as_string().ok());
                }
            }
            // Boş dışa aktarma değeri de açık bir seçimdir.
            FieldValue::Choice(order_choice(options, values))
        }
        FieldKind::Button | FieldKind::Signature => FieldValue::Text(String::new()),
    }
}

/// Tür, ad ve değer; dikdörtgen ve yerleşim hariç.
fn read_core(doc: &PdfDocument, xref: i32, trees: &mut Trees) -> R<(PdfObject, String, FieldKind, FieldValue)> {
    let obj = object(doc, xref)?;
    // Alanın kendisinin ve her atasının `/Kids` ağacı döngüsüz olmalı (`full_name` içinde denetlenir).
    let name = full_name(doc, xref, trees)?;
    let kind = classify(xref, &obj)?;
    let value = read_value(&obj, &kind);
    Ok((obj, name, kind, value))
}

pub(crate) fn finite_numbers(obj: &PdfObject) -> R<Vec<f32>> {
    if !obj.is_array()? || obj.len()? != 4 {
        return Err(invalid());
    }
    let mut out = Vec::new();
    for item in obj.array_iter()? {
        let item = item?;
        if !item.is_number()? || !item.as_float()?.is_finite() {
            return Err(invalid());
        }
        out.push(item.as_float()?);
    }
    Ok(out)
}

/// `/DA` içindeki `<boyut> Tf` (alanda ya da `/AcroForm`'da); 0 = otomatik.
fn font_size(obj: &PdfObject, form: Option<&PdfObject>) -> f32 {
    let da = obj
        .get_dict_inheritable("DA")
        .ok()
        .flatten()
        .or_else(|| form.and_then(|f| f.get_dict("DA").ok().flatten()))
        .and_then(|d| d.as_string().ok())
        .unwrap_or_default();
    let tokens: Vec<&str> = da.split_whitespace().collect();
    tokens
        .iter()
        .position(|t| *t == "Tf")
        .and_then(|i| i.checked_sub(1))
        .and_then(|i| tokens[i].parse::<f32>().ok())
        .filter(|s| s.is_finite() && *s >= 0.)
        .unwrap_or(0.)
}

fn align(obj: &PdfObject, form: Option<&PdfObject>) -> u8 {
    let q = int_of(obj, "Q").or_else(|| form.and_then(|f| f.get_dict("Q").ok().flatten()).and_then(|q| q.as_int().ok()));
    q.filter(|q| (0..=2).contains(q)).unwrap_or(0) as u8
}

/// Satır (`rows`) ya da sütun sırası. Ana eksende sıralanır; bir alan, satırın ilk alanının üstünden satırın en küçük
/// yüksekliğinin yarısından fazla aşağıdaysa yeni satır başlar (yükseklikleri farklı alanlar aynı satırda kalabilir).
/// Satır içinde ikinci eksene göre sıralanır.
fn sweep_order(fields: &[FieldView], mut ids: Vec<usize>, rows: bool) -> Vec<usize> {
    let main = |i: usize| if rows { (fields[i].rect.y, fields[i].rect.h) } else { (fields[i].rect.x, fields[i].rect.w) };
    let cross = |i: usize| if rows { fields[i].rect.x } else { fields[i].rect.y };
    ids.sort_by(|&a, &b| main(a).0.total_cmp(&main(b).0).then(cross(a).total_cmp(&cross(b))));
    let mut out = Vec::with_capacity(ids.len());
    let mut line: Vec<usize> = Vec::new();
    let (mut start, mut smallest) = (0f32, 0f32);
    for i in ids {
        let (at, size) = main(i);
        if line.is_empty() || at >= start + smallest / 2. {
            line.sort_by(|&a, &b| cross(a).total_cmp(&cross(b)));
            out.append(&mut line);
            (start, smallest) = (at, size);
        } else {
            smallest = smallest.min(size);
        }
        line.push(i);
    }
    line.sort_by(|&a, &b| cross(a).total_cmp(&cross(b)));
    out.append(&mut line);
    out
}

/// Sayfadaki alanları okur. Okunamayan alan listede yer almaz, `skipped` işaretlenir; sayfa yüklemesi başarısızsa hata.
pub(crate) fn read_page(doc: &Document, index: u32) -> Result<PageFields, CoreError> {
    let pdf = pdf_of(doc)?;
    let page = load_page(doc, index).map_err(|_| CoreError::Corrupt)?;
    let mut trees = Trees::default();
    let bounds = page.bounds().map_err(|_| CoreError::Corrupt)?;
    let ctm = page.ctm().map_err(|_| CoreError::Corrupt)?;
    let form = pdf.catalog().ok().and_then(|c| c.get_dict("AcroForm").ok().flatten());
    let mut result = PageFields { fields: Vec::new(), skipped: false };
    let annots = match page.object().get_dict("Annots") {
        Ok(Some(a)) if a.is_array().unwrap_or(false) => a,
        Ok(_) => return Ok(result),
        Err(_) => {
            result.skipped = true;
            return Ok(result);
        }
    };
    let mut seen = HashSet::new();
    let mut tabbable = Vec::new();
    for item in annots.array_iter().map_err(|_| CoreError::Corrupt)? {
        let Ok(item) = item else {
            result.skipped = true;
            continue;
        };
        if !item.is_dict().unwrap_or(false) || !is_widget(&item) {
            continue;
        }
        // Gizli ya da görünmez (Hidden = 2, NoView = 32) alan sunulmaz; hata sayılmaz.
        if item.get_dict("F").ok().flatten().and_then(|f| f.as_int().ok()).is_some_and(|f| f & (2 | 32) != 0) {
            continue;
        }
        let built = (|| -> R<Option<FieldView>> {
            let xref = item.as_indirect()?;
            if xref <= 0 {
                return Err(invalid());
            }
            let obj = object(&pdf, xref)?;
            let r = finite_numbers(&obj.get_dict("Rect")?.ok_or_else(invalid)?)?;
            let user = mupdf::Rect::new(r[0].min(r[2]), r[1].min(r[3]), r[0].max(r[2]), r[1].max(r[3]));
            // Alanı olmayan (örneğin görünmez imza alanı `[0 0 0 0]`) kutu sunulmaz; hata sayılmaz.
            if user.x1 - user.x0 <= 0. || user.y1 - user.y0 <= 0. {
                return Ok(None);
            }
            let no_rotate = obj.get_dict("F")?.and_then(|f| f.as_int().ok()).is_some_and(|f| f & NO_ROTATE != 0);
            // NoRotate kutusunun ekrandaki yerini MuPDF'in kendisi söyler (sol üst köşe sabit, kutu dönmez).
            let shown = if no_rotate {
                page.load_widget(xref)?.ok_or_else(invalid)?.annotation().bounds()?
            } else {
                user.transform(&ctm)
            };
            let rect = RectPt { x: shown.x0 - bounds.x0, y: shown.y0 - bounds.y0, w: shown.x1 - shown.x0, h: shown.y1 - shown.y0 };
            if ![rect.x, rect.y, rect.w, rect.h].into_iter().all(f32::is_finite) || rect.w <= 0. || rect.h <= 0. {
                return Err(invalid());
            }
            let (obj, name, kind, value) = read_core(&pdf, xref, &mut trees)?;
            let flags = FieldFlags::from_bits_truncate(int_of(&obj, "Ff").unwrap_or(0));
            Ok(Some(FieldView {
                obj: xref,
                name,
                kind,
                rect,
                value,
                readonly: flags.contains(FieldFlags::READ_ONLY),
                required: flags.contains(FieldFlags::REQUIRED),
                tab: u32::MAX,
                font_size: font_size(&obj, form.as_ref()),
                align: align(&obj, form.as_ref()),
            }))
        })();
        match built {
            Ok(Some(view)) if seen.insert(view.obj) => {
                let navigable = !view.readonly && !matches!(view.kind, FieldKind::Button | FieldKind::Signature);
                if navigable {
                    tabbable.push(result.fields.len());
                }
                result.fields.push(view);
            }
            Ok(_) => {}
            Err(_) => result.skipped = true,
        }
    }
    // Tab sırası: /Tabs R satır, C sütun (sayfanın /Rotate'inden sonraki, yani görünen koordinatlarda); yoksa ya da S ise /Annots sırası.
    let order = page.object().get_dict("Tabs").ok().flatten().and_then(|t| name_of(&t));
    match order.as_deref() {
        Some("R") => tabbable = sweep_order(&result.fields, tabbable, true),
        Some("C") => tabbable = sweep_order(&result.fields, tabbable, false),
        _ => {}
    }
    for (rank, i) in tabbable.into_iter().enumerate() {
        result.fields[i].tab = rank as u32;
    }
    Ok(result)
}

/// Kaynağın alan dizini: ad → sayfalar, özgün değerler. Sayfa yüklenmez; yalnız sayfa nesnelerinin `/Annots` dizileri okunur.
/// shortcut: ilk düzenlemede bütün sayfaların açıklama dizisi bir kez taranır (O(sayfa)); on binlerce sayfada tembel kur.
pub(crate) fn build_index(doc: &Document) -> Result<FieldIndex, CoreError> {
    let pdf = pdf_of(doc)?;
    let mut index = FieldIndex::default();
    let mut confirmed: HashSet<(String, u8)> = HashSet::new();
    let mut trees = Trees::default();
    for page in 0..doc.page_count() {
        let Ok(page_obj) = find_page(&pdf, page) else { continue };
        let Some(annots) = page_obj.get_dict("Annots").ok().flatten().filter(|a| a.is_array().unwrap_or(false)) else {
            continue;
        };
        for item in annots.array_iter().into_iter().flatten().flatten() {
            let Ok(xref) = item.as_indirect() else { continue };
            if xref <= 0 {
                continue;
            }
            if !is_widget(&item) {
                continue;
            }
            let Ok((obj, name, kind, value)) = read_core(&pdf, xref, &mut trees) else { continue };
            let pages = index.pages_by_name.entry((name.clone(), class(&kind))).or_default();
            if pages.last() != Some(&page) {
                pages.push(page);
            }
            // Grubun özgün değeri: seçenek düğmesinde `/AS`'i `Off` olmayan kutu seçili kutudur (`/V` yoksa değer de oradan gelir).
            let state = obj.get_dict("AS").ok().flatten().and_then(|a| name_of(&a));
            let key = (name, class(&kind));
            let FieldKind::Radio { on, in_unison, .. } = &kind else {
                index.original.entry(key).or_insert_with(|| Stored::plain(value));
                continue;
            };
            // `RadiosInUnison`: kutu numarası tutulmaz (bkz. `fields::stored_for`).
            let pick = |c: bool| (c && !in_unison).then_some(xref);
            let chosen = matches!(&value, FieldValue::Toggle(Some(v)) if state.as_deref() == Some(v.as_str()));
            let first_of_state = matches!(&value, FieldValue::Toggle(Some(v)) if v == on);
            match index.original.get_mut(&key) {
                None => {
                    if chosen {
                        confirmed.insert(key.clone());
                    }
                    index.original.insert(key, Stored { value, widget: pick(chosen || first_of_state) });
                }
                Some(entry) if entry.value == FieldValue::Toggle(None) && value != entry.value => {
                    entry.widget = pick(chosen || first_of_state);
                    entry.value = value;
                    if chosen {
                        confirmed.insert(key);
                    }
                }
                Some(entry) if entry.value == value && !confirmed.contains(&key) => {
                    if chosen {
                        entry.widget = pick(true);
                        confirmed.insert(key);
                    } else if entry.widget.is_none() && first_of_state {
                        entry.widget = pick(true);
                    }
                }
                Some(_) => {}
            }
        }
    }
    Ok(index)
}

fn js_action(action: &PdfObject) -> bool {
    action.is_dict().unwrap_or(false)
        && (action.get_dict("JS").ok().flatten().is_some()
            || action.get_dict("S").ok().flatten().and_then(|s| name_of(&s)).as_deref() == Some("JavaScript"))
}

fn node_has_script(obj: &PdfObject) -> bool {
    if obj.get_dict("A").ok().flatten().is_some_and(|a| js_action(&a)) {
        return true;
    }
    obj.get_dict("AA")
        .ok()
        .flatten()
        .filter(|aa| aa.is_dict().unwrap_or(false))
        .is_some_and(|aa| aa.dict_iter().into_iter().flatten().flatten().any(|(_, v)| js_action(&v)))
}

/// Alan ağacında (`/Kids`, derinlik 32, döngü korumalı) komut var mı.
fn tree_has_script(doc: &PdfDocument, fields: &PdfObject) -> bool {
    let mut stack: Vec<(i32, usize)> = fields.array_iter().into_iter().flatten().flatten().filter_map(|f| f.as_indirect().ok()).map(|x| (x, 0)).collect();
    let mut seen = HashSet::new();
    while let Some((x, depth)) = stack.pop() {
        if x <= 0 || depth > MAX_DEPTH || seen.len() > MAX_NODES || !seen.insert(x) {
            continue;
        }
        let Ok(node) = object(doc, x) else { continue };
        if node_has_script(&node) {
            return true;
        }
        if let Some(kids) = node.get_dict("Kids").ok().flatten().filter(|k| k.is_array().unwrap_or(false)) {
            stack.extend(kids.array_iter().into_iter().flatten().flatten().filter_map(|k| k.as_indirect().ok()).map(|k| (k, depth + 1)));
        }
    }
    false
}

/// Alan ağacında imza (`/FT /Sig`) ve basma düğmesi olmayan en az bir uç alan var mı (sayfa yüklenmez).
fn tree_has_fillable(doc: &PdfDocument, fields: &PdfObject) -> bool {
    let mut stack: Vec<(i32, usize)> = fields.array_iter().into_iter().flatten().flatten().filter_map(|f| f.as_indirect().ok()).map(|x| (x, 0)).collect();
    let mut seen = HashSet::new();
    while let Some((x, depth)) = stack.pop() {
        if x <= 0 || depth > MAX_DEPTH || seen.len() > MAX_NODES || !seen.insert(x) {
            continue;
        }
        let Ok(node) = object(doc, x) else { continue };
        let kids: Vec<i32> = node
            .get_dict("Kids")
            .ok()
            .flatten()
            .filter(|k| k.is_array().unwrap_or(false))
            .map(|k| k.array_iter().into_iter().flatten().flatten().filter_map(|k| k.as_indirect().ok()).collect())
            .unwrap_or_default();
        // Alt düğümü `/T` taşıyan düğüm ara düğümdür; yalnız parça (widget) çocuklu olan uç alandır.
        if kids.iter().any(|&k| object(doc, k).is_ok_and(|o| o.get_dict("T").ok().flatten().is_some())) {
            stack.extend(kids.into_iter().map(|k| (k, depth + 1)));
            continue;
        }
        let ft = node.get_dict_inheritable("FT").ok().flatten().and_then(|f| name_of(&f));
        let push = ft.as_deref() == Some("Btn") && FieldFlags::from_bits_truncate(int_of(&node, "Ff").unwrap_or(0)).contains(FieldFlags::PUSHBUTTON);
        if ft.as_deref() != Some("Sig") && !push {
            return true;
        }
    }
    false
}

/// Belgede `/AcroForm` var mı (sayfa yüklenmez).
pub(crate) fn has_form(doc: &Document) -> bool {
    pdf_of(doc).ok().and_then(|p| p.has_acro_form().ok()).unwrap_or(false)
}

/// Alan yoksa hemen döner; sayfa yüklenmez. `has_fields`: yalnız imza/basma düğmesi olan belgede yanlış.
pub(crate) fn form_info(doc: &Document) -> FormInfo {
    let none = FormInfo { has_fields: false, has_scripts: false, xfa: false };
    let Ok(pdf) = pdf_of(doc) else { return none };
    if !pdf.has_acro_form().unwrap_or(false) {
        return none;
    }
    let xfa = pdf.has_xfa_form().unwrap_or(false);
    let Ok(catalog) = pdf.catalog() else { return FormInfo { has_fields: true, has_scripts: false, xfa } };
    let names_js = catalog
        .get_dict("Names")
        .ok()
        .flatten()
        .and_then(|n| n.get_dict("JavaScript").ok().flatten())
        .is_some_and(|j| !j.is_null().unwrap_or(true));
    let form = catalog.get_dict("AcroForm").ok().flatten();
    let calc_order = form.as_ref().and_then(|f| f.get_dict("CO").ok().flatten()).is_some_and(|co| co.len().unwrap_or(0) > 0);
    let has_scripts = names_js
        || calc_order
        || form.as_ref().and_then(|f| f.get_dict("Fields").ok().flatten()).is_some_and(|f| tree_has_script(&pdf, &f));
    let has_fields = form.as_ref().and_then(|f| f.get_dict("Fields").ok().flatten()).is_some_and(|f| tree_has_fillable(&pdf, &f));
    FormInfo { has_fields, has_scripts, xfa }
}
