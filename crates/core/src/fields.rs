//! Form alanı modeli: türler, değerler, değişen değerlerin anlık görüntüsü ve denetim kuralları. Saf veri; belge bilmez
//! (belgeden okuma `fields_read.rs`'te).
use crate::marks::MarkPage;
use crate::{CoreError, DocInfo, RectPt};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub struct ChoiceOption {
    pub export: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FieldKind {
    Text { multiline: bool, comb: bool, max_len: Option<u32>, password: bool },
    Checkbox { on: String },
    Radio { on: String, no_toggle_off: bool, in_unison: bool },
    Combo { options: Vec<ChoiceOption>, editable: bool },
    List { options: Vec<ChoiceOption>, multi: bool },
    Button,
    Signature,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FieldValue {
    Text(String),
    /// Onay kutusu ve seçenek düğmesi: seçili açık durum adı; `None` = Off.
    Toggle(Option<String>),
    /// Dışa aktarma değerleri (seçenek sırasında).
    Choice(Vec<String>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct FieldView {
    /// Alan açıklamasının (widget) nesne numarası; sayfa içi kimlik.
    pub obj: i32,
    /// Tam ad (`/T` zinciri); değer anahtarı.
    pub name: String,
    pub kind: FieldKind,
    /// Ekran (döndürülmüş sayfa) koordinatları.
    pub rect: RectPt,
    pub value: FieldValue,
    pub readonly: bool,
    pub required: bool,
    /// Sayfa içi Tab sırası; sıraya girmeyen alanlar (düğme, imza, salt okunur) `u32::MAX`.
    pub tab: u32,
    /// 0 = otomatik.
    pub font_size: f32,
    /// `/Q`: 0 sol, 1 orta, 2 sağ.
    pub align: u8,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FieldsResult {
    pub fields: Vec<FieldView>,
    /// Bu sayfada okunamayan alan var (listede yer almaz).
    pub skipped: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FormInfo {
    pub has_fields: bool,
    pub has_scripts: bool,
    pub xfa: bool,
}

#[derive(Clone, Debug)]
pub struct SetFieldResult {
    pub info: DocInfo,
    pub fields: Vec<FieldView>,
    pub dropped_history: bool,
}

/// Bir alan adının (grubun) değeri. Seçenek düğmesinde `widget`, seçili kutunun nesne numarasıdır: `RadiosInUnison` kapalıyken
/// aynı açık durum adını taşıyan kardeşler ayrı seçeneklerdir ve yalnız ad ile ayırt edilemez.
#[derive(Clone, Debug, PartialEq)]
pub struct Stored {
    pub value: FieldValue,
    pub widget: Option<i32>,
}

impl Stored {
    pub(crate) fn plain(value: FieldValue) -> Self {
        Stored { value, widget: None }
    }
}

/// (kaynak, alanın tam adı, tür sınıfı): farklı türde aynı adlı alanlar ayrı anahtar taşır.
pub type FieldKey = (u32, String, u8);
/// Yalnız özgün değerinden farklı olanlar; geçmiş adımları değerleri paylaşır.
pub type FieldSnapshot = HashMap<FieldKey, Arc<Stored>>;

/// Anlık görüntü anahtarındaki tür sınıfı.
/// Arayüzün tür adından sınıf (`FieldKind` sınıflarıyla aynı); bilinmeyen ad `None`.
pub fn class_of_name(kind: &str) -> Option<u8> {
    Some(match kind {
        "text" => 0,
        "checkbox" => 1,
        "radio" => 2,
        "combo" => 3,
        "list" => 4,
        "button" | "signature" => 5,
        _ => return None,
    })
}

pub(crate) fn class(kind: &FieldKind) -> u8 {
    match kind {
        FieldKind::Text { .. } => 0,
        FieldKind::Checkbox { .. } => 1,
        FieldKind::Radio { .. } => 2,
        FieldKind::Combo { .. } => 3,
        FieldKind::List { .. } => 4,
        FieldKind::Button | FieldKind::Signature => 5,
    }
}

/// Değer türü alanın türüne uyuyor mu (farklı türde aynı adlı alanlar birbirinin değerini almasın).
pub(crate) fn kind_matches(kind: &FieldKind, value: &FieldValue) -> bool {
    matches!(
        (kind, value),
        (FieldKind::Text { .. }, FieldValue::Text(_))
            | (FieldKind::Checkbox { .. } | FieldKind::Radio { .. }, FieldValue::Toggle(_))
            | (FieldKind::Combo { .. } | FieldKind::List { .. }, FieldValue::Choice(_))
    )
}

/// Grubun değerinden bu kutunun görünen değeri: onay kutusu ve seçenek düğmesi yalnız kendi açık durumu seçiliyse seçili.
pub(crate) fn effective(view: &FieldView, stored: &Stored) -> FieldValue {
    if !kind_matches(&view.kind, &stored.value) {
        return view.value.clone();
    }
    let FieldValue::Toggle(chosen) = &stored.value else { return stored.value.clone() };
    let (on, selected) = match &view.kind {
        FieldKind::Checkbox { on } => (on, chosen.as_ref() == Some(on)),
        FieldKind::Radio { on, in_unison, .. } => {
            (on, chosen.as_ref() == Some(on) && (*in_unison || stored.widget.is_none_or(|w| w == view.obj)))
        }
        _ => return stored.value.clone(),
    };
    FieldValue::Toggle(selected.then(|| on.clone()))
}

/// Denetlenmiş yeni değerden grup değeri: seçenek düğmesinde seçilen kutu da saklanır.
pub(crate) fn stored_for(view: &FieldView, value: FieldValue) -> Stored {
    // `RadiosInUnison`: aynı açık durumdaki kutular birdir, kutu numarası karşılaştırmaya girmez.
    let widget = match (&view.kind, &value) {
        (FieldKind::Radio { in_unison: false, .. }, FieldValue::Toggle(Some(_))) => Some(view.obj),
        _ => None,
    };
    Stored { value, widget }
}

/// Bir kaynağın alan dizini: hangi ad hangi sayfalarda geçiyor, özgün değerler.
#[derive(Default)]
pub(crate) struct FieldIndex {
    pub pages_by_name: HashMap<(String, u8), Vec<u32>>,
    pub original: HashMap<(String, u8), Stored>,
}

#[derive(Default)]
pub(crate) struct FieldStore {
    /// Dosyadan okunan sayfa alanları (rect: kaynak sayfanın kendi dönüşü uygulanmış, `PageRef.rotation` uygulanmamış).
    pub file: HashMap<MarkPage, Vec<FieldView>>,
    pub loaded: HashSet<MarkPage>,
    pub skipped: HashSet<MarkPage>,
    pub index: HashMap<u32, FieldIndex>,
    /// Değeri değişmiş alanı olan sayfaların kalıcı geçici belgeleri (çizim; en çok 4 sayfa, en az kullanılan düşer).
    /// Kaynak bırakılınca düşer.
    pub temp: std::cell::RefCell<HashMap<MarkPage, crate::fields_write::TempPage>>,
    /// Üretilmiş alan görünümleri (çizim yolları paylaşır; ekleme olsun olmasın aynı görünüm yeniden üretilmez).
    pub aps: std::cell::RefCell<crate::fields_write::ApCache>,
    /// Yüklenmemiş sayfaların çizim için okunmuş alan listeleri (her çizimde yeniden okunmasın).
    pub unloaded: std::cell::RefCell<HashMap<MarkPage, std::rc::Rc<Vec<FieldView>>>>,
    /// Kaynak başına `/NeedAppearances` (bir kez okunur).
    pub need: std::cell::RefCell<HashMap<u32, bool>>,
    /// Son çizimde değeri yazılamayan alanı olan sayfalar.
    pub draw_failed: std::cell::RefCell<HashSet<MarkPage>>,
}

impl FieldStore {
    pub(crate) fn forget_source(&mut self, source: u32) {
        self.file.retain(|&(s, _), _| s != source);
        self.loaded.retain(|&(s, _)| s != source);
        self.skipped.retain(|&(s, _)| s != source);
        self.index.remove(&source);
        self.temp.borrow_mut().retain(|&(s, _), _| s != source);
        self.aps.borrow_mut().retain(|&(s, _), _| s != source);
        self.unloaded.borrow_mut().retain(|&(s, _), _| s != source);
        self.draw_failed.borrow_mut().retain(|&(s, _)| s != source);
        self.need.borrow_mut().remove(&source);
    }
}

const MAX_TEXT_CHARS: usize = 10_000;

fn is_unset(s: &str) -> bool {
    s.is_empty() || s == "Off"
}

fn text_ok(s: &str) -> bool {
    s.chars().take(MAX_TEXT_CHARS + 1).count() <= MAX_TEXT_CHARS && !s.contains('\0')
}

/// Seçimi seçenek sırasına dizer; listede olmayanlar verilen sırayla sona gider. Yinelenenler atılır.
pub(crate) fn order_choice(options: &[ChoiceOption], mut values: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    values.retain(|v| seen.insert(v.clone()));
    let rank = |v: &String| options.iter().position(|o| &o.export == v).unwrap_or(usize::MAX);
    values.sort_by_key(rank);
    values
}

/// Gelen değeri alanın türüne göre denetler ve düzgün biçime getirir (metin NFC, seçim seçenek sırasında).
/// `Ok(None)`: işlem değişiklik sayılmaz (`NoToggleToOff` seçenek düğmesine kapatma).
pub(crate) fn check(field: &FieldView, value: FieldValue) -> Result<Option<FieldValue>, CoreError> {
    let bad = || Err(CoreError::InvalidField);
    if field.readonly {
        return bad();
    }
    match (&field.kind, value) {
        (FieldKind::Text { max_len, multiline, .. }, FieldValue::Text(text)) => {
            let text = crate::render::marks_draw::nfc(&text);
            if (!multiline && text.contains(['\n', '\r'])) || !text_ok(&text) || max_len.is_some_and(|m| text.chars().count() > m as usize) {
                return bad();
            }
            Ok(Some(FieldValue::Text(text)))
        }
        (FieldKind::Checkbox { on }, FieldValue::Toggle(t)) => match t {
            Some(s) if &s != on => bad(),
            t => Ok(Some(FieldValue::Toggle(t))),
        },
        (FieldKind::Radio { on, no_toggle_off, .. }, FieldValue::Toggle(t)) => match t {
            Some(s) if &s != on => bad(),
            // Seçili olmayan kutuya "kapat" gelirse başka kutunun seçimi bozulmaz.
            None if *no_toggle_off || field.value == FieldValue::Toggle(None) => Ok(None),
            t => Ok(Some(FieldValue::Toggle(t))),
        },
        (FieldKind::Combo { options, editable }, FieldValue::Choice(values)) => {
            if values.len() > 1 || values.iter().any(|v| !text_ok(v)) {
                return bad();
            }
            // Tam eşleşen seçenek olduğu gibi kabul edilir; yoksa NFC'ye çevrilir.
            let values: Vec<String> = values
                .iter()
                .map(|v| if options.iter().any(|o| &o.export == v) { v.clone() } else { crate::render::marks_draw::nfc(v) })
                .collect();
            if !editable && values.iter().any(|v| !options.iter().any(|o| &o.export == v)) {
                return bad();
            }
            Ok(Some(FieldValue::Choice(values)))
        }
        (FieldKind::List { options, multi }, FieldValue::Choice(values)) => {
            let values = order_choice(options, values);
            if (!multi && values.len() > 1) || values.iter().any(|v| !options.iter().any(|o| &o.export == v)) {
                return bad();
            }
            Ok(Some(FieldValue::Choice(values)))
        }
        _ => bad(),
    }
}

/// Okunan `/V` değerini ("Off" ya da boş = kapalı) düzgün biçime getirir.
pub(crate) fn toggle_of(name: Option<String>) -> FieldValue {
    FieldValue::Toggle(name.filter(|n| !is_unset(n)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(kind: FieldKind, readonly: bool) -> FieldView {
        FieldView {
            obj: 1, name: "a".into(), kind, rect: RectPt { x: 0., y: 0., w: 1., h: 1. },
            value: FieldValue::Text(String::new()), readonly, required: false, tab: 0, font_size: 0., align: 0,
        }
    }

    fn opts(list: &[&str]) -> Vec<ChoiceOption> {
        list.iter().map(|s| ChoiceOption { export: (*s).into(), label: (*s).into() }).collect()
    }

    #[test]
    fn check_enforces_kind_rules() {
        let text = view(FieldKind::Text { multiline: false, comb: false, max_len: Some(3), password: false }, false);
        assert_eq!(check(&text, FieldValue::Text("abc".into())), Ok(Some(FieldValue::Text("abc".into()))));
        assert_eq!(check(&text, FieldValue::Text("abcd".into())), Err(CoreError::InvalidField));
        assert_eq!(check(&text, FieldValue::Toggle(None)), Err(CoreError::InvalidField));
        let readonly = view(FieldKind::Text { multiline: false, comb: false, max_len: None, password: false }, true);
        assert_eq!(check(&readonly, FieldValue::Text("a".into())), Err(CoreError::InvalidField));
        let list = view(FieldKind::List { options: opts(&["a", "b", "c"]), multi: true }, false);
        assert_eq!(
            check(&list, FieldValue::Choice(vec!["c".into(), "a".into(), "c".into()])),
            Ok(Some(FieldValue::Choice(vec!["a".into(), "c".into()])))
        );
        let radio = view(FieldKind::Radio { on: "K".into(), no_toggle_off: true, in_unison: false }, false);
        assert_eq!(check(&radio, FieldValue::Toggle(None)), Ok(None));
        assert_eq!(check(&radio, FieldValue::Toggle(Some("E".into()))), Err(CoreError::InvalidField));
        for kind in [FieldKind::Button, FieldKind::Signature] {
            assert_eq!(check(&view(kind, false), FieldValue::Text("x".into())), Err(CoreError::InvalidField));
        }
    }
}

#[cfg(test)]
#[path = "fields_tests.rs"]
mod ws_tests;
