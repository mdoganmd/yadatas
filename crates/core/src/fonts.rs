//! Gömülü olmayan yazı tipleri için Windows yazı tiplerini tembel bulur (`system-fonts` özelliği kapalı kalır).
//! Bu modül hiçbir şey yazdırmaz: yazı tipi adları ve yolları günlüğe gitmez.
use crate::{marks::FontName, render::marks_draw::embedding_allowed};
use mupdf::{CjkFontOrdering, Font, FontHints, FontLoader};
use std::cell::Cell;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontStats {
    pub index_built: bool,
    pub lookups: u64,
    pub hits: u64,
}

static INDEX_BUILT: AtomicBool = AtomicBool::new(false);
static LOOKUPS: AtomicU64 = AtomicU64::new(0);
static HITS: AtomicU64 = AtomicU64::new(0);

type Key = (String, bool, bool);
type Index = HashMap<Key, (PathBuf, i32)>;
static INDEX: OnceLock<Index> = OnceLock::new();
const FONT_BYTES_LIMIT: usize = 64 * 1024 * 1024;
#[derive(Default)]
struct FontBytesCache {
    files: VecDeque<(PathBuf, Arc<[u8]>)>,
    bytes: usize,
}
static BYTES: Mutex<Option<FontBytesCache>> = Mutex::new(None);

thread_local! { static MISSED: Cell<bool> = const { Cell::new(false) }; }

pub fn font_stats() -> FontStats {
    FontStats { index_built: INDEX_BUILT.load(Relaxed), lookups: LOOKUPS.load(Relaxed), hits: HITS.load(Relaxed) }
}

/// Bu iş parçacığında son çağrıdan beri bulunamayan bir yazı tipi istendi mi; okununca sıfırlanır.
pub fn take_missed() -> bool {
    MISSED.with(|m| m.replace(false))
}

/// Yükleyiciyi bir kez kaydeder (ikinci çağrı etkisiz). Windows dışında hiçbir şey yapmaz. Belge açılmadan önce çağrılır.
pub fn install_font_loader() {
    #[cfg(windows)]
    {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| mupdf::set_font_loader(WindowsFonts));
    }
}

const BASE14: [&str; 14] = [
    "helvetica", "helvetica-bold", "helvetica-oblique", "helvetica-boldoblique", "times-roman", "times-bold", "times-italic",
    "times-bolditalic", "courier", "courier-bold", "courier-oblique", "courier-boldoblique", "symbol", "zapfdingbats",
];

/// Temel 14 adı mı (alt küme öneki ve ayraç türü önemsiz)? MuPDF bunları kendi yazı tipleriyle çizer; dizine hiç bakılmaz.
fn is_base14(name: &str) -> bool {
    BASE14.contains(&base14_key(name).as_str())
}

fn base14_key(name: &str) -> String {
    strip_subset_prefix(name).chars()
        .map(|c| if matches!(c, ',' | ' ' | '_') { '-' } else { c.to_ascii_lowercase() }).collect()
}

const STYLE_WORDS: [&str; 8] = ["bold", "italic", "oblique", "bolditalic", "boldoblique", "regular", "roman", "normal"];

pub(crate) fn strip_subset_prefix(name: &str) -> &str {
    let b = name.as_bytes();
    if b.len() > 7 && b[6] == b'+' && b[..6].iter().all(u8::is_ascii_uppercase) { &name[7..] } else { name }
}

fn pdf_style(style: &str) -> String {
    style.strip_suffix("MT").or_else(|| style.strip_suffix("PS")).unwrap_or(style).to_lowercase()
}

/// "ABCDEF+Calibri-Bold" → ("calibri", true, false).
pub fn normalize_pdf_name(name: &str) -> (String, bool, bool) {
    let name = strip_subset_prefix(name);
    let (family, style) = match name.find(['-', ',']) {
        Some(i) => (&name[..i], &name[i + 1..]),
        None => (name, ""),
    };
    let mut family: String = family.chars().filter(|c| *c != ' ').collect();
    for suffix in ["PSMT", "PS", "MT"] {
        if let Some(f) = family.strip_suffix(suffix) {
            family = f.to_string();
            break;
        }
    }
    let style = pdf_style(style);
    let mut family = family.to_lowercase();
    if style.is_empty() {
        return (family, false, false);
    }
    if !STYLE_WORDS.contains(&style.as_str()) {
        family.push_str(&style);
        return (family, false, false);
    }
    (family, style.contains("bold"), style.contains("italic") || style.contains("oblique"))
}

/// Son ekleri (`MT`/`PS`) atılmamış aile adı: kayıt defterinde "Gill Sans MT" gibi ekli adlar vardır.
fn raw_family(name: &str) -> String {
    let name = strip_subset_prefix(name);
    let family = name.split(['-', ',']).next().unwrap_or("");
    family.chars().filter(|c| *c != ' ').collect::<String>().to_lowercase()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OriginalFace {
    pub path: PathBuf,
    pub index: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum FontRefusal {
    NotInstalled,
    StyleMissing,
    LicenseForbids,
    Unloadable,
}

fn exact_face(index: &Index, name: &str, bold: bool, italic: bool) -> Result<OriginalFace, FontRefusal> {
    let name = strip_subset_prefix(name);
    let (family, _, _) = normalize_pdf_name(name);
    let raw = if name.split_once(['-', ',']).is_none_or(|(_, style)| STYLE_WORDS.contains(&pdf_style(style).as_str())) {
        raw_family(name)
    } else {
        // SemiBold gibi ayrı yüzler normal aileye düşmez.
        family.clone()
    };
    let families = [raw.as_str(), family.as_str()];
    for family in families {
        if let Some((path, index)) = index.get(&(family.to_owned(), bold, italic)) {
            return Ok(OriginalFace { path: path.clone(), index: *index });
        }
    }
    if index.keys().any(|(name, _, _)| families.contains(&name.as_str())) {
        Err(FontRefusal::StyleMissing)
    } else {
        Err(FontRefusal::NotInstalled)
    }
}

pub fn resolve_original(family: &str, bold: bool, italic: bool) -> Result<OriginalFace, FontRefusal> {
    load_original(family, bold, italic).map(|(face, _)| face)
}

pub(crate) fn load_original(family: &str, bold: bool, italic: bool) -> Result<(OriginalFace, Font), FontRefusal> {
    let face = exact_face(font_index(), family, bold, italic)?;
    let bytes = file_bytes(&face.path).ok_or(FontRefusal::Unloadable)?;
    let font = Font::from_bytes_with_index(family, face.index, &bytes).map_err(|_| FontRefusal::Unloadable)?;
    if !embedding_allowed(&bytes, face.index as u32) {
        return Err(FontRefusal::LicenseForbids);
    }
    if !font.pdf_writing_supported() {
        return Err(FontRefusal::Unloadable);
    }
    Ok((face, font))
}

pub fn nearest_standard(family: &str, serif: bool, mono: bool) -> FontName {
    nearest_standard_with_match(family, serif, mono).0
}

pub(crate) fn nearest_standard_with_match(family: &str, serif: bool, mono: bool) -> (FontName, bool) {
    let base = base14_key(family);
    if BASE14.contains(&base.as_str()) {
        match base.split('-').next().unwrap_or_default() {
            "helvetica" => return (FontName::Arial, true),
            "times" => return (FontName::TimesNewRoman, true),
            "courier" => return (FontName::CourierNew, true),
            _ => {}
        }
    }
    let fallback = if mono {
        FontName::CourierNew
    } else if serif {
        FontName::TimesNewRoman
    } else {
        FontName::Arial
    };
    (fallback, false)
}

fn font_index() -> &'static Index {
    INDEX.get_or_init(|| {
        INDEX_BUILT.store(true, Relaxed);
        build_index()
    })
}

fn find<'a>(index: &'a Index, name: &str, hint_bold: bool, hint_italic: bool) -> Option<&'a (PathBuf, i32)> {
    let (family, bold, italic) = normalize_pdf_name(name);
    let (bold, italic) = (bold || hint_bold, italic || hint_italic);
    let raw = raw_family(name);
    let mut families = vec![family];
    if raw != families[0] {
        families.push(raw); // ek atılınca bulunamazsa ekli ad denenir
    }
    families.iter().find_map(|f| index.get(&(f.clone(), bold, italic)).or_else(|| {
        let regular = index.get(&(f.clone(), false, false));
        if regular.is_some() && (bold || italic) { MISSED.with(|m| m.set(true)); }
        regular
    }))
}

/// "Cambria & Cambria Math (TrueType)" → [("cambria",false,false,0), ("cambriamath",false,false,1)].
pub fn parse_registry_name(value_name: &str) -> Vec<(String, bool, bool, i32)> {
    let base = match value_name.rfind(" (") {
        Some(i) => &value_name[..i],
        None => value_name,
    };
    base.split(" & ")
        .enumerate()
        .map(|(i, part)| {
            let mut words: Vec<&str> = part.split_whitespace().collect();
            let (mut bold, mut italic) = (false, false);
            while let Some(w) = words.last() {
                match *w {
                    "Bold" => bold = true,
                    "Italic" | "Oblique" => italic = true,
                    "Regular" => {}
                    _ => break,
                }
                words.pop();
            }
            (words.concat().to_lowercase(), bold, italic, i as i32)
        })
        .collect()
}

#[cfg(windows)]
fn build_index() -> Index {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    use winreg::types::FromRegValue;
    use winreg::RegKey;
    let windir = std::env::var_os("WINDIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("C:\\Windows"));
    let mut map = HashMap::new();
    // HKCU sonra gelir ve aynı anahtarı ezer: kullanıcı yazı tipi önceliklidir.
    for hive in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
        let Ok(key) = RegKey::predef(hive).open_subkey("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Fonts") else {
            continue;
        };
        for (name, value) in key.enum_values().flatten() {
            let Ok(file) = String::from_reg_value(&value) else { continue };
            let path = PathBuf::from(&file);
            let path = if path.is_absolute() {
                path
            } else if hive == HKEY_CURRENT_USER {
                let Some(local) = std::env::var_os("LOCALAPPDATA") else { continue };
                PathBuf::from(local).join("Microsoft/Windows/Fonts").join(path)
            } else {
                windir.join("Fonts").join(path)
            };
            for (family, bold, italic, idx) in parse_registry_name(&name) {
                map.insert((family, bold, italic), (path.clone(), idx));
            }
        }
    }
    map
}

#[cfg(not(windows))]
fn build_index() -> Index {
    HashMap::new()
}

fn file_bytes(path: &PathBuf) -> Option<Arc<[u8]>> {
    let mut g = BYTES.lock().ok()?;
    let cache = g.get_or_insert_with(FontBytesCache::default);
    if let Some((_, b)) = cache.files.iter().find(|(p, _)| p == path) {
        return Some(b.clone());
    }
    let b: Arc<[u8]> = std::fs::read(path).ok()?.into();
    if b.len() <= FONT_BYTES_LIMIT {
        while cache.bytes + b.len() > FONT_BYTES_LIMIT {
            if let Some((_, old)) = cache.files.pop_front() { cache.bytes -= old.len(); }
        }
        cache.bytes += b.len();
        cache.files.push_back((path.clone(), b.clone()));
    }
    Some(b)
}

#[cfg(windows)]
struct WindowsFonts;

#[cfg(windows)]
impl FontLoader for WindowsFonts {
    fn load_font(&self, name: &str, hints: FontHints) -> Option<Font> {
        if is_base14(name) {
            return None;
        }
        LOOKUPS.fetch_add(1, Relaxed);
        let font = find(font_index(), name, hints.bold, hints.italic).and_then(|(path, idx)| {
            let bytes = file_bytes(path)?;
            Font::from_bytes_with_index(name, *idx, &bytes).ok()
        });
        match font {
            Some(f) => {
                HITS.fetch_add(1, Relaxed);
                Some(f)
            }
            None => {
                MISSED.with(|m| m.set(true));
                None
            }
        }
    }

    // CJK ve yedek (glif bulunamadı) istekleri bu aşamada yanıtlanmaz: ayrı karar ister.
    fn load_cjk_font(&self, _: &str, _: CjkFontOrdering, _: bool) -> Option<Font> {
        None
    }
    fn load_fallback_font(&self, _: u32, _: u32, _: FontHints) -> Option<Font> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn style_missing_is_refused_not_regular() {
        let mut index = Index::new();
        index.insert(("testfamily".into(), false, false), (PathBuf::from("regular.ttf"), 0));
        assert_eq!(exact_face(&index, "Test Family", false, true), Err(FontRefusal::StyleMissing));
        assert_eq!(exact_face(&index, "Absent", false, true), Err(FontRefusal::NotInstalled));
    }

    #[cfg(windows)]
    #[test]
    fn font_name_non_utf8_does_not_panic() {
        let (face, _) = load_original("Cambria", false, false).unwrap();
        let bytes = file_bytes(&face.path).unwrap();
        // MuPDF'in 32 baytlık alanı son karakteri ortadan keser.
        let prefix = "a".repeat(30);
        let font = Font::from_bytes_with_index(&format!("{prefix}İ"), face.index, &bytes).unwrap();
        assert_eq!(font.name(), format!("{prefix}�"));
    }

    #[cfg(windows)]
    #[test]
    fn font_bytes_cache_is_bounded() {
        let dir = std::env::temp_dir().join(format!("pdf-font-cache-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let paths: Vec<_> = (0..3).map(|i| dir.join(format!("{i}.ttf"))).collect();
        for path in &paths {
            std::fs::write(path, vec![1u8; 24 * 1024 * 1024]).unwrap();
            assert_eq!(file_bytes(path).unwrap().len(), 24 * 1024 * 1024);
        }
        // İlk dosya elde tutulan Arc'lardan bağımsız olarak önbellekten düşmeli.
        std::fs::remove_file(&paths[0]).unwrap();
        assert!(file_bytes(&paths[0]).is_none());
        assert!(file_bytes(&paths[1]).is_some());
        assert!(file_bytes(&paths[2]).is_some());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn bold_request_served_by_regular_reports_substitution() {
        let mut index = Index::new();
        index.insert(("testfamily".into(), false, false), (PathBuf::from("regular.ttf"), 0));
        take_missed();
        assert!(find(&index, "TestFamily-Bold", false, false).is_some());
        assert!(take_missed());
        assert!(find(&index, "TestFamily", false, true).is_some());
        assert!(take_missed());
        assert!(find(&index, "TestFamily", false, false).is_some());
        assert!(!take_missed());
    }

    #[test]
    fn normalizes_pdf_font_names() {
        assert_eq!(normalize_pdf_name("ABCDEF+Calibri-Bold"), ("calibri".into(), true, false));
        assert_eq!(normalize_pdf_name("Calibri,BoldItalic"), ("calibri".into(), true, true));
        assert_eq!(normalize_pdf_name("TimesNewRomanPS-BoldItalicMT"), ("timesnewroman".into(), true, true));
        assert_eq!(normalize_pdf_name("Arial-BoldMT"), ("arial".into(), true, false));
        assert_eq!(normalize_pdf_name("SegoeUI-Semibold"), ("segoeuisemibold".into(), false, false));
        assert_eq!(normalize_pdf_name("Tahoma-Oblique"), ("tahoma".into(), false, true));
        assert_eq!(normalize_pdf_name("Verdana"), ("verdana".into(), false, false));
        assert_eq!(normalize_pdf_name("Segoe UI"), ("segoeui".into(), false, false));
    }

    #[test]
    fn base14_names_short_circuit() {
        let names = BASE14.iter().map(|n| n.to_string()).chain(
            ["Helvetica", "Helvetica-Bold", "Times-Roman", "Times-BoldItalic", "Courier-BoldOblique", "ZapfDingbats", "Symbol"].map(String::from),
        );
        for n in names {
            for v in [n.clone(), n.to_uppercase(), format!("ABCDEF+{n}"), n.replace('-', ",")] {
                assert!(is_base14(&v), "{v}");
            }
        }
        assert!(is_base14("Times Roman") && is_base14("Helvetica_Bold"));
        assert!(!is_base14("Arial") && !is_base14("TimesNewRoman") && !is_base14("Calibri,Bold") && !is_base14("abcdef+Arial"));
    }

    #[cfg(windows)]
    #[test]
    fn base14_lookups_leave_stats_and_flag_untouched() {
        let before = font_stats();
        for n in BASE14 {
            assert!(WindowsFonts.load_font(&format!("ABCDEF+{}", n.to_uppercase()), FontHints::default()).is_none());
        }
        assert_eq!(font_stats(), before);
        assert!(!take_missed());
    }

    #[test]
    fn retries_with_the_unstripped_family() {
        let mut index = Index::new();
        for (n, b, i, k) in parse_registry_name("Gill Sans MT Bold (TrueType)") {
            index.insert((n, b, i), (PathBuf::from("gill.ttf"), k));
        }
        index.insert(("arial".into(), false, false), (PathBuf::from("arial.ttf"), 0));
        assert!(find(&index, "GillSansMT-Bold", false, false).is_some());
        assert!(find(&index, "GillSansMT,Bold", false, false).is_some());
        assert!(find(&index, "Arial-BoldMT", false, false).is_some());
        assert!(find(&index, "YokBoyle", false, false).is_none());
        assert_eq!(raw_family("ABCDEF+TimesNewRomanPS-BoldMT"), "timesnewromanps");
    }

    #[test]
    fn parses_registry_value_names() {
        assert_eq!(parse_registry_name("Arial Bold Italic (TrueType)"), vec![("arial".into(), true, true, 0)]);
        assert_eq!(
            parse_registry_name("Cambria & Cambria Math (TrueType)"),
            vec![("cambria".into(), false, false, 0), ("cambriamath".into(), false, false, 1)]
        );
        assert_eq!(parse_registry_name("Segoe UI Semibold (TrueType)"), vec![("segoeuisemibold".into(), false, false, 0)]);
        assert_eq!(parse_registry_name("Calibri Bold (TrueType)"), vec![("calibri".into(), true, false, 0)]);
        assert_eq!(parse_registry_name("Verdana (TrueType)"), vec![("verdana".into(), false, false, 0)]);
    }
}
