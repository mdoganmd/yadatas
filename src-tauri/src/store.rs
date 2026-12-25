use crate::dto::{ColorDto, ErrorDto};
use crate::window_state::WindowState;
use pdf_core::CoreError;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LightSurface {
    A,
    #[default]
    C,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Backdrop {
    #[default]
    Opaque,
    Acrylic,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    Tr,
    En,
}

/// Kitap modunda sayfa arası: bitişik ya da aralıklı.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum BookGap {
    #[default]
    Joined,
    Gap,
}

/// Çıktı klasörü sorusu: her seferinde sor, kaynağın klasörü, ya da sabit klasör.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum OutputMode {
    #[default]
    Ask,
    Source,
    Fixed,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub theme: Theme,
    pub light_surface: LightSurface,
    pub backdrop: Backdrop,
    pub lang: Option<Lang>,
    pub remember_history: bool,
    pub auto_recovery: bool,
    pub open_links: bool,
    pub output_mode: OutputMode,
    pub output_dir: Option<String>,
    pub pinned_tools: Vec<String>,
    pub thumbs_width: Option<u32>,
    pub print_printer: Option<String>,
    pub print_color: Option<ColorDto>,
    pub markdown: Option<MarkdownPrefs>,
    pub book_cover_alone: bool,
    pub book_gap: BookGap,
    /// Güncelleme denetimi izni; yok = henüz sorulmadı.
    pub update_consent: Option<bool>,
    pub ocr_background: bool,
    pub ocr_lang: Lang,
    /// Aşağıdaki üçünü yalnız Rust yazar (yamada yoklar).
    pub update_last_check: Option<u64>,
    pub update_found: Option<String>,
    pub last_run_version: Option<String>,
}

/// Dönüştürücüdeki Markdown seçimlerinin son hali; değerleri arayüz doğrular, bozuk değer varsayılana düşer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct MarkdownPrefs {
    pub paper: Option<String>,
    pub margin: Option<String>,
    pub size: Option<String>,
    pub strip_headers: Option<bool>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SettingsPatch {
    pub theme: Option<Theme>,
    pub light_surface: Option<LightSurface>,
    pub backdrop: Option<Backdrop>,
    #[serde(deserialize_with = "nullable_setting")]
    pub lang: Option<Option<Lang>>,
    pub remember_history: Option<bool>,
    pub auto_recovery: Option<bool>,
    pub open_links: Option<bool>,
    pub output_mode: Option<OutputMode>,
    #[serde(deserialize_with = "nullable_setting")]
    pub output_dir: Option<Option<String>>,
    pub pinned_tools: Option<Vec<String>>,
    #[serde(deserialize_with = "nullable_setting")]
    pub thumbs_width: Option<Option<u32>>,
    #[serde(deserialize_with = "nullable_setting")]
    pub print_printer: Option<Option<String>>,
    #[serde(deserialize_with = "nullable_setting")]
    pub print_color: Option<Option<ColorDto>>,
    /// Alan alan birleşir: yalnız gönderilen alanlar değişir.
    pub markdown: Option<MarkdownPrefs>,
    pub book_cover_alone: Option<bool>,
    pub book_gap: Option<BookGap>,
    pub update_consent: Option<bool>,
    pub ocr_background: Option<bool>,
    pub ocr_lang: Option<Lang>,
}

// Gönderilmeyen alan korunur; açıkça gönderilen null değeri temizler.
fn nullable_setting<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::deserialize(deserializer).map(Some)
}

impl SettingsPatch {
    fn merge(self, current: &Settings) -> Settings {
        Settings {
            theme: self.theme.unwrap_or(current.theme),
            light_surface: self.light_surface.unwrap_or(current.light_surface),
            backdrop: self.backdrop.unwrap_or(current.backdrop),
            lang: self.lang.unwrap_or(current.lang),
            remember_history: self.remember_history.unwrap_or(current.remember_history),
            auto_recovery: self.auto_recovery.unwrap_or(current.auto_recovery),
            open_links: self.open_links.unwrap_or(current.open_links),
            output_mode: self.output_mode.unwrap_or(current.output_mode),
            output_dir: self.output_dir.unwrap_or_else(|| current.output_dir.clone()),
            pinned_tools: self.pinned_tools.unwrap_or_else(|| current.pinned_tools.clone()),
            thumbs_width: self.thumbs_width.unwrap_or(current.thumbs_width),
            print_printer: self.print_printer.unwrap_or_else(|| current.print_printer.clone()),
            print_color: self.print_color.unwrap_or(current.print_color),
            markdown: match self.markdown {
                None => current.markdown.clone(),
                Some(p) => {
                    let c = current.markdown.clone().unwrap_or_default();
                    Some(MarkdownPrefs {
                        paper: p.paper.or(c.paper),
                        margin: p.margin.or(c.margin),
                        size: p.size.or(c.size),
                        strip_headers: p.strip_headers.or(c.strip_headers),
                    })
                }
            },
            book_cover_alone: self.book_cover_alone.unwrap_or(current.book_cover_alone),
            book_gap: self.book_gap.unwrap_or(current.book_gap),
            update_consent: self.update_consent.or(current.update_consent),
            ocr_background: self.ocr_background.unwrap_or(current.ocr_background),
            ocr_lang: self.ocr_lang.unwrap_or(current.ocr_lang),
            update_last_check: current.update_last_check,
            update_found: current.update_found.clone(),
            last_run_version: current.last_run_version.clone(),
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: Theme::System,
            light_surface: LightSurface::C,
            backdrop: Backdrop::Opaque,
            lang: None,
            remember_history: true,
            auto_recovery: false,
            open_links: true,
            output_mode: OutputMode::Ask,
            output_dir: None,
            pinned_tools: Vec::new(),
            thumbs_width: None,
            print_printer: None,
            print_color: None,
            markdown: None,
            book_cover_alone: true,
            book_gap: BookGap::Joined,
            update_consent: None,
            ocr_background: true,
            ocr_lang: Lang::Tr,
            update_last_check: None,
            update_found: None,
            last_run_version: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FileStamp {
    pub size: u64,
    pub mtime_ms: u64,
}

pub fn stamp(path: &Path) -> Option<FileStamp> {
    let m = std::fs::metadata(path).ok()?;
    let mtime_ms = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as u64;
    Some(FileStamp { size: m.len(), mtime_ms })
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Resume {
    pub page: u32,
    pub zoom: f32,
    pub offset_frac: f32,
    pub book: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub path: PathBuf,
    pub page: u32,
    pub zoom: f32,
    pub offset_frac: f32,
    // Eski geçmiş dosyalarında yok: kitap modu kapalı sayılır (eski coverAlone alanı yok sayılır).
    #[serde(default)]
    pub book: bool,
    pub size: u64,
    pub mtime_ms: u64,
}

pub const HISTORY_MAX: usize = 100;
const SIGNATURE_LIMIT: usize = 3;
pub(crate) const IMAGE_LIMIT: u64 = 100 * 1024 * 1024;
/// İmza dosyası ve `add_image_bytes` baytları için üst sınır.
pub const SIGNATURE_LIMIT_BYTES: u64 = 5 * 1024 * 1024;
const PNG_HEADER: &[u8] = b"\x89PNG\r\n\x1a\n";
const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedSignature {
    pub id: String,
    pub created: u64,
    /// Bozuk dosyada `null`; arayüz yine listeler ve silinebilir yapar.
    pub png_base64: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub broken: bool,
    /// Kullanıcının verdiği ad; yoksa `null` ve arayüz `default_n` ile "İmza N" gösterir.
    pub name: Option<String>,
    pub default_n: u32,
}

const NAME_MAX_CHARS: usize = 40;

/// `signatures/names.json` değeri: yazı = kullanıcı adı, sayı = kayıtta atanan varsayılan "İmza N" numarası.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
enum NameEntry {
    Custom(String),
    Default(u32),
}

fn default_style_number(name: &str) -> Option<u32> {
    let n = name.strip_prefix("İmza ").or_else(|| name.strip_prefix("Signature "))?;
    (n.bytes().all(|b| b.is_ascii_digit()) && !n.starts_with('0')).then(|| n.parse().ok()).flatten()
}

/// Her imzanın varsayılan numarası: kayıtlı numaralar ve "İmza N" biçimli adlar dolu sayılır;
/// kaydı olmayan (eski) imzalar oluşturulma sırasıyla en küçük boş numarayı alır. `ids` eskiden yeniye.
fn default_numbers(ids: &[String], names: &BTreeMap<String, NameEntry>) -> HashMap<String, u32> {
    let mut used = std::collections::HashSet::new();
    let mut out = HashMap::new();
    for id in ids {
        match names.get(id) {
            Some(NameEntry::Default(n)) => { used.insert(*n); out.insert(id.clone(), *n); }
            Some(NameEntry::Custom(name)) => { used.extend(default_style_number(name)); }
            None => {}
        }
    }
    for id in ids.iter().filter(|id| !names.contains_key(*id)) {
        let n = (1..).find(|n| !used.contains(n)).unwrap_or(1);
        used.insert(n);
        out.insert(id.clone(), n);
    }
    out
}

fn signature_error(_: impl std::fmt::Debug) -> ErrorDto {
    ErrorDto { code: "signature_store_failed", page: None, draft: None, reason: None }
}

/// Yalnız ilk bileşeni sürücü harfi olan mutlak yol (ağ sürücüsü dahil); UNC, `\\?\`, `\\.\` ve karışık ayraçlı biçimler reddedilir.
/// Dosya açılmadan önce `is_file` denetlenir; yol reddedilirse `image_invalid`.
fn local_file(path: &str) -> Result<&Path, CoreError> {
    let path = Path::new(path);
    let disk = matches!(path.components().next(), Some(std::path::Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_)));
    if !disk || !path.is_absolute() || path.to_string_lossy().contains('\0') {
        return Err(CoreError::ImageInvalid);
    }
    match fs::metadata(path) {
        Ok(m) if m.is_file() => Ok(path),
        Ok(_) => Err(CoreError::ImageInvalid),
        Err(e) if e.kind() == ErrorKind::NotFound => Err(CoreError::NotFound),
        Err(_) => Err(CoreError::ImageInvalid),
    }
}

pub(crate) fn read_image(path: &str, limit: u64) -> Result<Vec<u8>, CoreError> {
    let path = local_file(path)?;
    read_limited(path, limit)
}

fn read_limited(path: &Path, limit: u64) -> Result<Vec<u8>, CoreError> {
    let open_error = |e: std::io::Error| match e.raw_os_error() {
        Some(32 | 33) => CoreError::Locked,
        _ if e.kind() == ErrorKind::NotFound => CoreError::NotFound,
        _ => CoreError::ImageInvalid,
    };
    let file = File::open(path).map_err(open_error)?;
    let metadata = file.metadata().map_err(open_error)?;
    if !metadata.is_file() {
        return Err(CoreError::ImageInvalid);
    }
    if metadata.len() > limit {
        return Err(CoreError::ImageTooLarge);
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    // Dosya metadata okunduktan sonra büyürse okuma yine sınırlı kalır.
    file.take(limit + 1).read_to_end(&mut bytes).map_err(open_error)?;
    if bytes.len() as u64 > limit {
        return Err(CoreError::ImageTooLarge);
    }
    Ok(bytes)
}

/// Yalnız çıplak base64 kabul edilir; `data:image/png;base64,` öneki geçersizdir (arayüz öneki kendisi atar).
pub(crate) fn decode_signature(encoded: &str) -> Result<Vec<u8>, CoreError> {
    let encoded = encoded.as_bytes();
    let padding = if encoded.ends_with(b"==") { 2 } else { usize::from(encoded.ends_with(b"=")) };
    let length = (encoded.len() / 4 * 3).saturating_sub(padding);
    if length as u64 > SIGNATURE_LIMIT_BYTES {
        return Err(CoreError::ImageTooLarge);
    }
    let (chunks, remainder) = encoded.as_chunks::<4>();
    if !remainder.is_empty() {
        return Err(CoreError::ImageInvalid);
    }
    let digit = |b| match b {
        b'A'..=b'Z' => Ok(b - b'A'),
        b'a'..=b'z' => Ok(b - b'a' + 26),
        b'0'..=b'9' => Ok(b - b'0' + 52),
        b'+' => Ok(62),
        b'/' => Ok(63),
        _ => Err(CoreError::ImageInvalid),
    };
    let mut decoded = Vec::with_capacity(length);
    for (i, &[a, b, c, d]) in chunks.iter().enumerate() {
        let last = i + 1 == chunks.len();
        let (a, b) = (digit(a)?, digit(b)?);
        decoded.push(a << 2 | b >> 4);
        if last && padding == 2 && b & 0x0f == 0 {
            break;
        }
        let c = digit(c)?;
        decoded.push(b << 4 | c >> 2);
        if last && padding == 1 && c & 0x03 == 0 {
            break;
        }
        decoded.push(c << 6 | digit(d)?);
    }
    if !decoded.starts_with(PNG_HEADER) {
        return Err(CoreError::ImageInvalid);
    }
    Ok(decoded)
}

pub(crate) fn encode_base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let a = chunk[0];
        let b = chunk.get(1).copied().unwrap_or(0);
        let c = chunk.get(2).copied().unwrap_or(0);
        let digit = |value: u8| char::from(BASE64[value as usize]);
        out.push(digit(a >> 2));
        out.push(digit((a & 3) << 4 | b >> 4));
        out.push(if chunk.len() >= 2 { digit((b & 15) << 2 | c >> 6) } else { '=' });
        out.push(if chunk.len() == 3 { digit(c & 63) } else { '=' });
    }
    out
}

fn signature_id(id: &str) -> Option<u128> {
    let value = id.parse::<u128>().ok()?;
    (value.to_string() == id).then_some(value)
}

pub struct Store {
    dir: PathBuf,
    settings: Mutex<Settings>,
    history: Mutex<Vec<HistoryEntry>>, // en yeni başta
    signatures: Mutex<()>,
}

fn key(p: &Path) -> String {
    p.to_string_lossy().to_lowercase()
}

fn valid(e: &HistoryEntry) -> bool {
    e.page != 0
        && e.zoom.is_finite()
        && (0.25..=4.0).contains(&e.zoom)
        && e.offset_frac.is_finite()
        && (0.0..=1.0).contains(&e.offset_frac)
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path).inspect_err(|_| { let _ = std::fs::remove_file(&tmp); })
}

impl Store {
    /// Dosya yoksa ya da bozuksa varsayılanlar; bu çağrı hiçbir dosya yazmaz.
    pub fn load(dir: PathBuf) -> Store {
        // Alan alan okunur: geçersiz bir alan yalnızca kendi varsayılanına düşer, diğer ayarlar korunur.
        let mut settings = Settings::default();
        if let Some(serde_json::Value::Object(m)) = std::fs::read(dir.join("settings.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()) {
            fn field<T: serde::de::DeserializeOwned>(m: &serde_json::Map<String, serde_json::Value>, k: &str, out: &mut T) {
                if let Some(v) = m.get(k).and_then(|v| serde_json::from_value(v.clone()).ok()) {
                    *out = v;
                }
            }
            field(&m, "theme", &mut settings.theme);
            field(&m, "lightSurface", &mut settings.light_surface);
            field(&m, "backdrop", &mut settings.backdrop);
            field(&m, "lang", &mut settings.lang);
            field(&m, "rememberHistory", &mut settings.remember_history);
            field(&m, "autoRecovery", &mut settings.auto_recovery);
            field(&m, "openLinks", &mut settings.open_links);
            field(&m, "outputMode", &mut settings.output_mode);
            field(&m, "outputDir", &mut settings.output_dir);
            field(&m, "pinnedTools", &mut settings.pinned_tools);
            field(&m, "thumbsWidth", &mut settings.thumbs_width);
            field(&m, "printPrinter", &mut settings.print_printer);
            field(&m, "printColor", &mut settings.print_color);
            field(&m, "bookCoverAlone", &mut settings.book_cover_alone);
            field(&m, "bookGap", &mut settings.book_gap);
            field(&m, "updateConsent", &mut settings.update_consent);
            field(&m, "ocrBackground", &mut settings.ocr_background);
            field(&m, "ocrLang", &mut settings.ocr_lang);
            field(&m, "updateLastCheck", &mut settings.update_last_check);
            field(&m, "updateFound", &mut settings.update_found);
            settings.update_found.take_if(|v| crate::update::version(v).is_none());
            field(&m, "lastRunVersion", &mut settings.last_run_version);
            // Dört alan ayrı okunur: biri bozuksa yalnız o varsayılana düşer.
            if let Some(serde_json::Value::Object(md)) = m.get("markdown") {
                let mut p = MarkdownPrefs::default();
                field(md, "paper", &mut p.paper);
                field(md, "margin", &mut p.margin);
                field(md, "size", &mut p.size);
                field(md, "stripHeaders", &mut p.strip_headers);
                settings.markdown = Some(p);
            }
        }
        let mut history: Vec<HistoryEntry> = std::fs::read(dir.join("history.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
            .and_then(|v| match v.get("entries") {
                Some(serde_json::Value::Array(a)) => Some(a.clone()),
                _ => None,
            })
            .unwrap_or_default()
            .into_iter()
            .filter_map(|v| serde_json::from_value::<HistoryEntry>(v).ok())
            .filter(valid)
            .collect();
        history.truncate(HISTORY_MAX);
        Store { dir, settings: Mutex::new(settings), history: Mutex::new(history), signatures: Mutex::new(()) }
    }

    fn signature_files(&self) -> Result<Vec<u128>, ErrorDto> {
        let entries = match fs::read_dir(self.dir.join("signatures")) {
            Ok(entries) => entries,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(signature_error(e)),
        };
        let mut ids = Vec::new();
        for entry in entries {
            let entry = entry.map_err(signature_error)?;
            if let Some(id) = entry.file_name().to_str().and_then(|name| name.strip_suffix(".png")).and_then(signature_id) {
                if entry.file_type().map_err(signature_error)?.is_file() {
                    ids.push(id);
                }
            }
        }
        ids.sort_unstable_by(|a, b| b.cmp(a));
        Ok(ids)
    }

    /// Yalnız eksik dosya ve geçersiz JSON boş sayılır (imza dosyalarına dokunulmaz); başka okuma hatası hata döner ki geçici bir kilit adları sildirmesin.
    fn read_names(&self) -> Result<BTreeMap<String, NameEntry>, ErrorDto> {
        match fs::read(self.dir.join("signatures").join("names.json")) {
            Ok(b) => Ok(serde_json::from_slice(&b).unwrap_or_default()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(BTreeMap::new()),
            Err(e) => Err(signature_error(e)),
        }
    }

    fn write_names(&self, names: &BTreeMap<String, NameEntry>) -> Result<(), ErrorDto> {
        let bytes = serde_json::to_vec(names).map_err(signature_error)?;
        let path = self.dir.join("signatures").join("names.json");
        // Bozuk dosya üzerine yazılmadan önce yan dosyaya alınır.
        if fs::read(&path).is_ok_and(|b| serde_json::from_slice::<BTreeMap<String, NameEntry>>(&b).is_err()) {
            let _ = fs::rename(&path, path.with_extension("json.bad"));
        }
        write_atomic(&path, &bytes).map_err(signature_error)
    }

    /// Kaydı olmayan (eski) imzalara şimdiki numaralarını kalıcı yazar; sonraki değişiklik diğerlerini kaydırmaz.
    fn pin_defaults(&self, names: &mut BTreeMap<String, NameEntry>) -> Result<(), ErrorDto> {
        let ascending: Vec<String> = self.signature_files()?.iter().rev().map(u128::to_string).collect();
        for (id, n) in default_numbers(&ascending, names) {
            names.entry(id).or_insert(NameEntry::Default(n));
        }
        Ok(())
    }

    pub fn rename_signature(&self, id: &str, name: &str) -> Result<(), ErrorDto> {
        let _lock = self.lock_signatures();
        let time = signature_id(id).ok_or_else(|| signature_error(()))?;
        let name = name.trim();
        if name.is_empty() || name.chars().count() > NAME_MAX_CHARS || name.chars().any(char::is_control) || !self.signature_files()?.contains(&time) {
            return Err(signature_error(()));
        }
        let mut names = self.read_names()?;
        self.pin_defaults(&mut names)?;
        names.insert(id.to_string(), NameEntry::Custom(name.to_string()));
        self.write_names(&names)
    }

    fn lock_signatures(&self) -> std::sync::MutexGuard<'_, ()> {
        self.signatures.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Bozuk (okunamayan, büyük ya da PNG olmayan) dosya listeden düşmez: `broken` olarak gelir, silinebilir.
    pub fn list_signatures(&self) -> Result<Vec<SavedSignature>, ErrorDto> {
        let _lock = self.lock_signatures();
        let files = self.signature_files()?;
        let names = self.read_names().unwrap_or_default();
        let ascending: Vec<String> = files.iter().rev().map(u128::to_string).collect();
        let numbers = default_numbers(&ascending, &names);
        files.into_iter().map(|time| {
            let id = time.to_string();
            let path = self.dir.join("signatures").join(format!("{id}.png"));
            // Zaman değeri u64'e sığmayan ad yalnız o kaydı bozuk yapar.
            let created = u64::try_from(time / 1_000_000);
            let png_base64 = created.is_ok().then(|| read_limited(&path, SIGNATURE_LIMIT_BYTES).ok()).flatten()
                .filter(|bytes| bytes.starts_with(PNG_HEADER))
                .map(|bytes| encode_base64(&bytes));
            let created = created.unwrap_or(0);
            let name = match names.get(&id) { Some(NameEntry::Custom(n)) => Some(n.clone()), _ => None };
            let default_n = numbers.get(&id).copied().unwrap_or(1);
            Ok(SavedSignature { id, created, broken: png_base64.is_none(), png_base64, name, default_n })
        }).collect()
    }

    pub fn save_signature(&self, png_base64: &str) -> Result<String, ErrorDto> {
        self.save_signature_bytes(&decode_signature(png_base64)?)
    }

    /// Baytlar çekirdeğin görsel denetiminden geçer; sınır ve imza sayısı denetlenir.
    pub fn save_signature_bytes(&self, bytes: &[u8]) -> Result<String, ErrorDto> {
        if bytes.len() as u64 > SIGNATURE_LIMIT_BYTES {
            return Err(CoreError::ImageTooLarge.into());
        }
        pdf_core::check_image(bytes)?;
        let _lock = self.lock_signatures();
        let ids = self.signature_files()?;
        if ids.len() >= SIGNATURE_LIMIT {
            return Err(ErrorDto { code: "signature_limit", page: None, draft: None, reason: None });
        }
        let mut time = SystemTime::now().duration_since(UNIX_EPOCH).map_err(signature_error)?.as_nanos();
        let dir = self.dir.join("signatures");
        // Aynı saat değerinde art arda gelen kayıtlar da ayrı dosyalar alır.
        loop {
            let id = time.to_string();
            let path = dir.join(format!("{id}.png"));
            match fs::symlink_metadata(&path) {
                Ok(_) => {
                    time = time.checked_add(1).ok_or_else(|| signature_error(()))?;
                    continue;
                }
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) => return Err(signature_error(e)),
            }
            if let Err(e) = write_atomic(&path, bytes) {
                let _ = fs::remove_file(path.with_extension("png.tmp"));
                return Err(signature_error(e));
            }
            // Varsayılan numara kayıtta verilir; yazılamazsa liste yine konuma göre bir numara gösterir.
            if let Ok(mut names) = self.read_names() {
                if self.pin_defaults(&mut names).is_ok() {
                    let _ = self.write_names(&names);
                }
            }
            return Ok(id);
        }
    }

    /// Dosyadan imza: okunur, en uzun kenarı 1024 px'e küçültülüp PNG'ye çevrilir; 5 MB sınırı küçültülmüş baytlara uygulanır.
    pub fn save_signature_from_path(&self, path: &str, crop: Option<pdf_core::CropRect>) -> Result<String, ErrorDto> {
        let bytes = read_image(path, IMAGE_LIMIT)?;
        // Kırpma tam çözünürlükte yapılır; saklanan, kırpılmış ve 1024 px'e sığdırılmış halidir.
        let png = match crop {
            Some(crop) => pdf_core::crop_png(&bytes, crop, 1024)?,
            None => pdf_core::fit_png(&bytes, 1024)?,
        };
        self.save_signature_bytes(&png)
    }

    pub fn delete_signature(&self, id: &str) -> Result<(), ErrorDto> {
        let _lock = self.lock_signatures();
        signature_id(id).ok_or_else(|| signature_error(()))?;
        // Eski imzaların numaraları silmeden önce sabitlenir; silme sonrası yazılır.
        let mut names = self.read_names().ok();
        if let Some(n) = names.as_mut() {
            if self.pin_defaults(n).is_err() { names = None; }
        }
        let result = match fs::remove_file(self.dir.join("signatures").join(format!("{id}.png"))) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            Err(e) => Err(signature_error(e)),
        };
        if let (Ok(()), Some(mut names)) = (&result, names) {
            names.remove(id);
            let _ = self.write_names(&names);
        }
        result
    }

    pub fn settings(&self) -> Settings {
        self.settings.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn auto_recovery(&self) -> bool {
        self.settings.lock().unwrap_or_else(|e| e.into_inner()).auto_recovery
    }

    pub fn update(&self, patch: SettingsPatch) -> std::io::Result<Settings> {
        let mut cur = self.settings.lock().unwrap_or_else(|e| e.into_inner());
        let merged = patch.merge(&cur);
        self.write_settings(&merged)?;
        *cur = merged.clone();
        Ok(merged)
    }

    /// Rust'ın kendi yazdığı alanlar için; değişiklik yoksa dosyaya dokunmaz.
    pub fn record(&self, change: impl FnOnce(&mut Settings)) -> std::io::Result<()> {
        let mut cur = self.settings.lock().unwrap_or_else(|e| e.into_inner());
        let mut next = cur.clone();
        change(&mut next);
        next.update_found.take_if(|v| crate::update::version(v).is_none());
        if next != *cur {
            self.write_settings(&next)?;
            *cur = next;
        }
        Ok(())
    }

    fn write_settings(&self, settings: &Settings) -> std::io::Result<()> {
        let bytes = serde_json::to_vec_pretty(settings).map_err(std::io::Error::other)?;
        write_atomic(&self.dir.join("settings.json"), &bytes)
    }

    #[cfg(test)]
    pub fn set_settings(&self, settings: Settings) -> std::io::Result<()> {
        let mut cur = self.settings.lock().unwrap_or_else(|e| e.into_inner());
        self.write_settings(&settings)?;
        *cur = settings;
        Ok(())
    }

    pub fn window_state(&self) -> Option<WindowState> {
        let bytes = fs::read(self.dir.join("window-state.json")).ok()?;
        let state: WindowState = serde_json::from_slice(&bytes).ok()?;
        state.normal.has_valid_size().then_some(state)
    }

    pub fn set_window_state(&self, state: WindowState) -> std::io::Result<()> {
        let bytes = serde_json::to_vec(&state).map_err(std::io::Error::other)?;
        write_atomic(&self.dir.join("window-state.json"), &bytes)
    }

    fn on(&self) -> bool {
        self.settings.lock().unwrap_or_else(|e| e.into_inner()).remember_history
    }

    fn save(&self, h: &[HistoryEntry]) -> std::io::Result<()> {
        let bytes = serde_json::to_vec(&serde_json::json!({ "version": 1, "entries": h }))
            .map_err(std::io::Error::other)?;
        write_atomic(&self.dir.join("history.json"), &bytes)
    }

    /// Geçmiş kapalıysa None döner ve hiçbir şey yazmaz. Aynı yol ve aynı damga: Some(konum), kayıt başa taşınır.
    /// Damga farklı ya da kayıt yok: kayıt sayfa 1, zoom 1, offset 0 ile başa yazılır, None döner.
    pub fn opened(&self, path: &Path, stamp: FileStamp) -> Option<Resume> {
        if !self.on() {
            return None;
        }
        let mut h = self.history.lock().unwrap_or_else(|e| e.into_inner());
        let k = key(path);
        let existed = h.iter().any(|e| key(&e.path) == k);
        let mut entry = match h.iter().position(|e| key(&e.path) == k) {
            Some(i) => h.remove(i),
            None => HistoryEntry { path: path.to_path_buf(), page: 1, zoom: 1.0, offset_frac: 0.0, book: false, size: stamp.size, mtime_ms: stamp.mtime_ms },
        };
        let same = entry.size == stamp.size && entry.mtime_ms == stamp.mtime_ms;
        let resume = (existed && same).then_some(Resume { page: entry.page, zoom: entry.zoom, offset_frac: entry.offset_frac, book: entry.book });
        if !same {
            entry = HistoryEntry { path: entry.path, page: 1, zoom: 1.0, offset_frac: 0.0, book: false, size: stamp.size, mtime_ms: stamp.mtime_ms };
        }
        h.insert(0, entry);
        h.truncate(HISTORY_MAX);
        let _ = self.save(&h); // yazma hatası yok sayılır
        resume
    }

    /// Kaydetme sonrası: `old` kaydı (varsa) yeni yola ve yeni damgaya taşınır, kalınan yer korunur;
    /// `new` için eski bir kayıt varsa düşer. Geçmiş kapalıysa ya da `old` kaydı yoksa hiçbir şey yapmaz.
    pub fn moved(&self, old: &Path, new: &Path, stamp: FileStamp) {
        if !self.on() {
            return;
        }
        let mut h = self.history.lock().unwrap_or_else(|e| e.into_inner());
        let Some(i) = h.iter().position(|e| key(&e.path) == key(old)) else { return };
        let mut entry = h.remove(i);
        h.retain(|e| key(&e.path) != key(new));
        entry.path = new.to_path_buf();
        entry.size = stamp.size;
        entry.mtime_ms = stamp.mtime_ms;
        h.insert(0, entry);
        let _ = self.save(&h);
    }

    /// Geçmiş kapalıysa hiçbir şey yapmaz. Değerler temizlenir.
    pub fn update_position(&self, path: &Path, stamp: FileStamp, page: u32, zoom: f32, offset_frac: f32, book: bool) -> std::io::Result<()> {
        if !self.on() {
            return Ok(());
        }
        let zoom = if zoom.is_finite() { zoom.clamp(0.25, 4.0) } else { 1.0 };
        let offset_frac = if offset_frac.is_nan() { 0.0 } else { offset_frac.clamp(0.0, 1.0) };
        let mut h = self.history.lock().unwrap_or_else(|e| e.into_inner());
        let k = key(path);
        let mut entry = HistoryEntry { path: path.to_path_buf(), page: page.max(1), zoom, offset_frac, book, size: stamp.size, mtime_ms: stamp.mtime_ms };
        if let Some(i) = h.iter().position(|e| key(&e.path) == k) {
            entry.path = h.remove(i).path;
        }
        h.insert(0, entry);
        h.truncate(HISTORY_MAX);
        self.save(&h)
    }

    /// Geçmiş kapalıysa boş. En yeni önce, en çok n kayıt.
    pub fn recent(&self, n: usize) -> Vec<HistoryEntry> {
        if !self.on() {
            return Vec::new();
        }
        self.history.lock().unwrap_or_else(|e| e.into_inner()).iter().take(n).cloned().collect()
    }

    /// Belleği boşaltır, history.json dosyasını siler (yoksa hata değildir).
    pub fn clear_history(&self) -> std::io::Result<()> {
        self.history.lock().unwrap_or_else(|e| e.into_inner()).clear();
        match std::fs::remove_file(self.dir.join("history.json")) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    const SIGNATURE_PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jL5sAAAAASUVORK5CYII=";

    #[test]
    fn signature_store_roundtrip_and_delete() {
        let dir = dir("signature-roundtrip");
        let store = Store::load(dir.clone());
        assert!(store.list_signatures().unwrap().is_empty());
        let ids: Vec<_> = (0..3).map(|_| store.save_signature(SIGNATURE_PNG).unwrap()).collect();
        assert_eq!(store.save_signature(SIGNATURE_PNG).unwrap_err().code, "signature_limit");
        let store = Store::load(dir.clone());
        let saved = store.list_signatures().unwrap();
        assert_eq!(saved.len(), 3);
        for id in &ids {
            let signature = saved.iter().find(|s| s.id == *id).unwrap();
            assert_eq!(signature.png_base64.as_deref(), Some(SIGNATURE_PNG));
            assert!(signature.created > 0);
            let bytes = std::fs::read(dir.join("signatures").join(format!("{id}.png"))).unwrap();
            assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        }
        store.delete_signature(&ids[0]).unwrap();
        assert_eq!(store.list_signatures().unwrap().len(), 2);
        assert!(!dir.join("signatures").join(format!("{}.png", ids[0])).exists());
        store.save_signature(SIGNATURE_PNG).unwrap();
    }

    #[test]
    fn signature_names_default_rename_delete_and_corrupt_file() {
        let dir = dir("signature-names");
        let store = Store::load(dir.clone());
        let ids: Vec<_> = (0..3).map(|_| store.save_signature(SIGNATURE_PNG).unwrap()).collect();
        let numbers = |store: &Store| store.list_signatures().unwrap().iter().rev().map(|s| (s.name.clone(), s.default_n)).collect::<Vec<_>>();
        assert_eq!(numbers(&store), vec![(None, 1), (None, 2), (None, 3)]);
        // Silinen numara en küçük boş olarak yeniden verilir.
        store.delete_signature(&ids[1]).unwrap();
        assert!(!std::fs::read_to_string(dir.join("signatures/names.json")).unwrap().contains(&ids[1]));
        let again = store.save_signature(SIGNATURE_PNG).unwrap();
        assert_eq!(store.list_signatures().unwrap().iter().find(|s| s.id == again).unwrap().default_n, 2);
        // Yeniden adlandırma: kırpılır, kalıcıdır, camelCase `name` döner.
        store.rename_signature(&ids[0], "  Ayşe  ").unwrap();
        let reopened = Store::load(dir.clone());
        let listed = reopened.list_signatures().unwrap();
        assert_eq!(listed.iter().find(|s| s.id == ids[0]).unwrap().name.as_deref(), Some("Ayşe"));
        assert_eq!(serde_json::to_value(&listed[0]).unwrap()["defaultN"].as_u64().is_some(), true);
        // "İmza N" biçimli ad o numarayı dolu sayar.
        store.rename_signature(&ids[2], "İmza 1").unwrap();
        store.delete_signature(&again).unwrap();
        let next = store.save_signature(SIGNATURE_PNG).unwrap();
        assert_eq!(store.list_signatures().unwrap().iter().find(|s| s.id == next).unwrap().default_n, 2);
        // Doğrulama.
        for bad in ["", "   ", "a
b", &"x".repeat(41)] {
            assert_eq!(store.rename_signature(&ids[0], bad).unwrap_err().code, "signature_store_failed");
        }
        store.rename_signature(&ids[0], &"x".repeat(40)).unwrap();
        assert_eq!(store.rename_signature("123", "Ad").unwrap_err().code, "signature_store_failed");
        assert_eq!(store.rename_signature("abc", "Ad").unwrap_err().code, "signature_store_failed");
        // Bozuk names.json: imzalar kaybolmaz, varsayılanlara dönülür.
        std::fs::write(dir.join("signatures/names.json"), b"{broken").unwrap();
        let listed = store.list_signatures().unwrap();
        assert_eq!(listed.len(), 3);
        assert!(listed.iter().all(|s| s.name.is_none() && s.png_base64.is_some()));
        let mut n: Vec<_> = listed.iter().map(|s| s.default_n).collect();
        n.sort();
        assert_eq!(n, vec![1, 2, 3]);
    }

    #[test]
    fn legacy_signature_numbers_stay_put_and_names_file_is_handled_carefully() {
        let dir = dir("signature-legacy-numbers");
        let store = Store::load(dir.clone());
        let sigs = dir.join("signatures");
        std::fs::create_dir_all(&sigs).unwrap();
        let bytes = decode_signature(SIGNATURE_PNG).unwrap();
        let ids = ["1000000000000000000", "2000000000000000000", "3000000000000000000"];
        for id in ids { std::fs::write(sigs.join(format!("{id}.png")), &bytes).unwrap(); }
        let get = |store: &Store| store.list_signatures().unwrap().into_iter().map(|s| (s.id, s.name, s.default_n)).collect::<Vec<_>>();
        store.rename_signature(ids[0], "Ad").unwrap();
        store.delete_signature(ids[1]).unwrap();
        // Yeniden adlandırma ve silme geri kalanların numarasını kaydırmadı.
        assert_eq!(get(&store), vec![(ids[2].to_string(), None, 3), (ids[0].to_string(), Some("Ad".to_string()), 1)]);
        // M7: yalnız sade ASCII rakamlı, başında sıfır olmayan numara dolu sayılır.
        assert_eq!(default_style_number("İmza 7"), Some(7));
        for bad in ["İmza 07", "İmza ٣", "İmza +3", "İmza "] { assert_eq!(default_style_number(bad), None, "{bad}"); }
        // M4: bozuk names.json yazmadan önce .bad olarak saklanır.
        std::fs::write(sigs.join("names.json"), b"{broken").unwrap();
        store.rename_signature(ids[2], "Yeni").unwrap();
        assert_eq!(std::fs::read(sigs.join("names.json.bad")).unwrap(), b"{broken");
        // M3: names.json okunamazsa (burada: klasör) rename hata döner, imza kaybolmaz.
        std::fs::remove_file(sigs.join("names.json")).unwrap();
        std::fs::create_dir(sigs.join("names.json")).unwrap();
        assert_eq!(store.rename_signature(ids[2], "Başka").unwrap_err().code, "signature_store_failed");
        assert_eq!(store.list_signatures().unwrap().len(), 2);
    }

    #[test]
    fn signature_store_failure_is_reported() {
        let dir = dir("signature-failure");
        std::fs::create_dir_all(&dir).unwrap();
        // Dosyayla kapatılan klasör yolu Windows'ta da yazmayı kesin olarak engeller.
        std::fs::write(dir.join("signatures"), b"occupied").unwrap();
        let store = Store::load(dir);
        assert_eq!(store.save_signature(SIGNATURE_PNG).unwrap_err().code, "signature_store_failed");
        assert_eq!(store.list_signatures().unwrap_err().code, "signature_store_failed");
    }

    #[test]
    fn image_path_checks_file_size_before_image_contents() {
        let dir = dir("oversized-image");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("oversized.png");
        File::create(&path).unwrap().set_len(IMAGE_LIMIT + 1).unwrap();
        assert_eq!(read_image(path.to_str().unwrap(), IMAGE_LIMIT).unwrap_err(), CoreError::ImageTooLarge);
    }

    fn signature_path(dir: &Path, id: &str) -> PathBuf {
        dir.join("signatures").join(format!("{id}.png"))
    }

    #[test]
    fn broken_signature_files_are_listed_and_deletable() {
        let dir = dir("signature-broken");
        let store = Store::load(dir.clone());
        let good = store.save_signature(SIGNATURE_PNG).unwrap();
        let (bad, big) = ("100000000000000000000", "200000000000000000000");
        std::fs::write(signature_path(&dir, bad), b"not a png").unwrap();
        File::create(signature_path(&dir, big)).unwrap().set_len(SIGNATURE_LIMIT_BYTES + 1).unwrap();
        let listed = store.list_signatures().unwrap();
        assert_eq!(listed.len(), 3);
        let json = serde_json::to_value(&listed).unwrap();
        assert_eq!(json[0], serde_json::json!({ "id": big, "created": 200000000000000u64, "pngBase64": null, "broken": true, "name": null, "defaultN": 3 }));
        assert_eq!(json[1], serde_json::json!({ "id": bad, "created": 100000000000000u64, "pngBase64": null, "broken": true, "name": null, "defaultN": 2 }));
        assert_eq!(json[2]["id"], good);
        assert_eq!(json[2]["pngBase64"], SIGNATURE_PNG);
        assert!(json[2].get("broken").is_none());
        // Bozuk dosyalar sınır sayımında yer alır; hiçbiri sessizce silinmez.
        assert_eq!(store.save_signature(SIGNATURE_PNG).unwrap_err().code, "signature_limit");
        assert!(signature_path(&dir, bad).exists());
        store.delete_signature(bad).unwrap();
        store.delete_signature(big).unwrap();
        assert_eq!(store.list_signatures().unwrap().len(), 1);
        store.save_signature(SIGNATURE_PNG).unwrap();
    }

    #[test]
    fn signature_with_overflowing_timestamp_is_only_that_entry_broken() {
        let dir = dir("signature-overflow");
        let store = Store::load(dir.clone());
        let good = store.save_signature(SIGNATURE_PNG).unwrap();
        let huge = u128::MAX.to_string();
        std::fs::write(signature_path(&dir, &huge), decode_signature(SIGNATURE_PNG).unwrap()).unwrap();
        let json = serde_json::to_value(store.list_signatures().unwrap()).unwrap();
        assert_eq!(json[0], serde_json::json!({ "id": huge, "created": 0, "pngBase64": null, "broken": true, "name": null, "defaultN": 2 }));
        assert_eq!(json[1]["id"], good);
        assert!(json[1].get("broken").is_none());
    }

    #[test]
    fn signature_size_limit_and_image_check() {
        let dir = dir("signature-size");
        let store = Store::load(dir.clone());
        let png = decode_signature(SIGNATURE_PNG).unwrap();
        let mut big = png.clone();
        big.resize(SIGNATURE_LIMIT_BYTES as usize + 1, 0);
        assert_eq!(store.save_signature_bytes(&big).unwrap_err().code, "image_too_large");
        assert_eq!(encode_base64(&big).len() % 4, 0);
        assert_eq!(decode_signature(&encode_base64(&big)).unwrap_err(), CoreError::ImageTooLarge);
        // Başlığı PNG olan ama çözülemeyen veri çekirdeğin denetiminde elenir.
        assert_eq!(store.save_signature_bytes(&png[..20]).unwrap_err().code, "image_invalid");
        assert_eq!(store.save_signature(&format!("data:image/png;base64,{SIGNATURE_PNG}")).unwrap_err().code, "image_invalid");
        assert!(!dir.exists());
        store.save_signature_bytes(&png).unwrap();
    }

    #[test]
    fn image_paths_must_be_absolute_local_files() {
        let dir = dir("image-paths");
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.png");
        fs::write(&file, decode_signature(SIGNATURE_PNG).unwrap()).unwrap();
        let path = file.to_str().unwrap();
        assert!(read_image(path, IMAGE_LIMIT).is_ok());
        for bad in [r"\\server\share\a.png", r"\\?\C:\a.png", r"\\.\pipe\a", "//server/share/a.png", r"\/server\share\a.png", r"/\server/share/a.png", "a.png", r"C:a.png", r"..\a.png", ""] {
            assert_eq!(read_image(bad, IMAGE_LIMIT).unwrap_err(), CoreError::ImageInvalid, "{bad}");
        }
        assert_eq!(read_image(dir.to_str().unwrap(), IMAGE_LIMIT).unwrap_err(), CoreError::ImageInvalid);
        assert_eq!(read_image(dir.join("yok.png").to_str().unwrap(), IMAGE_LIMIT).unwrap_err(), CoreError::NotFound);
        assert_eq!(read_image(path, 10).unwrap_err(), CoreError::ImageTooLarge);
    }

    #[cfg(windows)]
    #[test]
    fn locked_image_maps_to_locked() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = dir("image-locked");
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.png");
        fs::write(&file, decode_signature(SIGNATURE_PNG).unwrap()).unwrap();
        let hold = fs::OpenOptions::new().read(true).write(true).share_mode(0).open(&file).unwrap();
        assert_eq!(read_image(file.to_str().unwrap(), IMAGE_LIMIT).unwrap_err(), CoreError::Locked);
        drop(hold);
    }

    #[test]
    fn signature_from_path_is_saved_as_png() {
        let dir = dir("signature-from-path");
        let store = Store::load(dir.join("data"));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.png");
        fs::write(&file, decode_signature(SIGNATURE_PNG).unwrap()).unwrap();
        let id = store.save_signature_from_path(file.to_str().unwrap(), None).unwrap();
        let saved = fs::read(signature_path(&dir.join("data"), &id)).unwrap();
        assert!(saved.starts_with(PNG_HEADER));
        assert_eq!(store.save_signature_from_path(r"\\server\share\a.png", None).unwrap_err().code, "image_invalid");
        fs::write(&file, b"plain text").unwrap();
        assert_eq!(store.save_signature_from_path(file.to_str().unwrap(), None).unwrap_err().code, "image_invalid");
        assert_eq!(store.save_signature_from_path(dir.join("yok.png").to_str().unwrap(), None).unwrap_err().code, "not_found");
    }

    /// Sıkıştırmasız (stored) RGB PNG: yalnız büyük dosya üretmek için.
    fn raw_png(w: u32, h: u32) -> Vec<u8> {
        fn crc(data: &[u8]) -> u32 {
            let mut c = !0u32;
            for &b in data {
                c ^= u32::from(b);
                for _ in 0..8 {
                    c = if c & 1 == 1 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
                }
            }
            !c
        }
        fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
            out.extend((data.len() as u32).to_be_bytes());
            let body: Vec<u8> = kind.iter().chain(data).copied().collect();
            out.extend(&body);
            out.extend(crc(&body).to_be_bytes());
        }
        let raw: Vec<u8> = (0..h).flat_map(|_| std::iter::once(0).chain(std::iter::repeat(7).take(w as usize * 3))).collect();
        let mut z = vec![0x78, 0x01];
        let blocks: Vec<&[u8]> = raw.chunks(65535).collect();
        for (i, b) in blocks.iter().enumerate() {
            z.push(u8::from(i + 1 == blocks.len()));
            z.extend((b.len() as u16).to_le_bytes());
            z.extend((!(b.len() as u16)).to_le_bytes());
            z.extend(*b);
        }
        let (mut a, mut s) = (1u32, 0u32);
        for &b in &raw {
            a = (a + u32::from(b)) % 65521;
            s = (s + a) % 65521;
        }
        z.extend(((s << 16) | a).to_be_bytes());
        let mut out = PNG_HEADER.to_vec();
        chunk(&mut out, b"IHDR", &[&w.to_be_bytes()[..], &h.to_be_bytes(), &[8, 2, 0, 0, 0]].concat());
        chunk(&mut out, b"IDAT", &z);
        chunk(&mut out, b"IEND", &[]);
        out
    }

    #[test]
    fn large_photo_signature_is_downscaled_not_rejected() {
        let dir = dir("signature-photo");
        let store = Store::load(dir.join("data"));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("photo.png");
        fs::write(&file, raw_png(1600, 1600)).unwrap();
        assert!(fs::metadata(&file).unwrap().len() > SIGNATURE_LIMIT_BYTES);
        let id = store.save_signature_from_path(file.to_str().unwrap(), None).unwrap();
        let saved = fs::read(signature_path(&dir.join("data"), &id)).unwrap();
        let size = pdf_core::check_image(&saved).unwrap();
        assert_eq!((size.width, size.height), (1024.0, 1024.0));
    }

    #[test]
    fn cropped_photo_signature_keeps_only_the_cropped_part() {
        let dir = dir("signature-crop");
        let store = Store::load(dir.join("data"));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("photo.png");
        fs::write(&file, raw_png(1600, 1600)).unwrap();
        let crop = pdf_core::CropRect { x: 0.25, y: 0.5, w: 0.5, h: 0.25 }; // 800x400
        let id = store.save_signature_from_path(file.to_str().unwrap(), Some(crop)).unwrap();
        let size = pdf_core::check_image(&fs::read(signature_path(&dir.join("data"), &id)).unwrap()).unwrap();
        assert_eq!((size.width, size.height), (800.0, 400.0));
    }

    #[test]
    fn signature_lock_survives_poisoning() {
        let store = std::sync::Arc::new(Store::load(dir("signature-poison")));
        let held = store.clone();
        let _ = std::thread::spawn(move || {
            let _guard = held.signatures.lock().unwrap();
            panic!("poison");
        }).join();
        assert!(store.signatures.is_poisoned());
        assert!(store.list_signatures().unwrap().is_empty());
        store.save_signature(SIGNATURE_PNG).unwrap();
    }

    #[test]
    fn signature_store_rejects_invalid_input_and_ids() {
        let dir = dir("signature-invalid");
        let store = Store::load(dir.clone());
        assert_eq!(store.save_signature("not base64").unwrap_err().code, "image_invalid");
        assert_eq!(store.save_signature("dGV4dA==").unwrap_err().code, "image_invalid");
        assert_eq!(store.delete_signature("../settings").unwrap_err().code, "signature_store_failed");
        assert!(!dir.exists());
    }
    use super::*;
    use crate::window_state::WindowRect;
    use std::fs;
    use std::path::{Path, PathBuf};

    fn dir(name: &str) -> PathBuf {
        crate::testtmp::dir(&format!("store-{name}"))
    }
    const S: FileStamp = FileStamp { size: 10, mtime_ms: 20 };

    #[test]
    fn window_state_survives_reload_in_its_data_dir() {
        let d = dir("window-roundtrip");
        let store = Store::load(d.clone());
        let normal = WindowRect { x: -1200, y: 80, width: 1200, height: 750 };
        for maximized in [true, false] {
            let state = WindowState { normal, maximized };
            store.set_window_state(state).unwrap();
            assert_eq!(Store::load(d.clone()).window_state(), Some(state));
        }
        assert_eq!(Store::load(dir("another-data-dir")).window_state(), None);
    }

    #[test]
    fn missing_or_invalid_window_state_uses_defaults() {
        let d = dir("bad-window-state");
        assert_eq!(Store::load(d.clone()).window_state(), None);
        assert!(!d.exists());
        fs::create_dir_all(&d).unwrap();
        for json in [
            "{",
            r#"{"normal":{"x":0,"y":0,"width":1280,"height":800}}"#,
            r#"{"maximized":"yes","normal":{"x":0,"y":0,"width":1280,"height":800}}"#,
            r#"{"maximized":true,"normal":{"x":0,"y":0,"width":0,"height":800}}"#,
            r#"{"maximized":false,"normal":{"x":0,"y":0,"width":1280,"height":-800}}"#,
            r#"{"maximized":false,"normal":{"x":0,"y":0,"width":1280,"height":65536}}"#,
        ] {
            fs::write(d.join("window-state.json"), json).unwrap();
            assert_eq!(Store::load(d.clone()).window_state(), None, "{json}");
        }
    }

    #[test] fn defaults_when_missing() {
        let d = dir("defaults");
        let s = Store::load(d.clone());
        assert_eq!(s.settings(), Settings::default());
        assert_eq!(s.settings().output_mode, OutputMode::Ask);
        assert!(s.settings().output_dir.is_none() && s.settings().pinned_tools.is_empty());
        assert!(s.recent(5).is_empty());
        assert!(!d.exists());
    }
    #[test] fn corrupt_files_give_defaults() {
        let d = dir("corrupt"); fs::create_dir_all(&d).unwrap();
        fs::write(d.join("settings.json"), "{yarım").unwrap();
        fs::write(d.join("history.json"), r#"{"version":1,"entries":[{"path":"C:\\a.pdf","page":3,"zoom":"abc","offsetFrac":0.1,"size":1,"mtimeMs":2},
            {"path":"C:\\b.pdf","page":2,"zoom":1.5,"offsetFrac":9,"size":1,"mtimeMs":2},{"path":"C:\\c.pdf","page":4,"zoom":1.5,"offsetFrac":0.5,"size":1,"mtimeMs":2}]}"#).unwrap();
        let s = Store::load(d);
        assert_eq!(s.settings().theme, Theme::System);
        let r = s.recent(5);
        assert_eq!(r.len(), 1); assert_eq!(r[0].path, PathBuf::from(r"C:\c.pdf"));
    }
    #[test] fn one_invalid_setting_keeps_the_others() {
        let d = dir("perfield"); fs::create_dir_all(&d).unwrap();
        fs::write(d.join("settings.json"), r#"{"theme":"blue","lang":"en","rememberHistory":false,"openLinks":true}"#).unwrap();
        let s = Store::load(d).settings();
        assert_eq!(s.theme, Theme::System); assert_eq!(s.lang, Some(Lang::En)); assert!(!s.remember_history);
    }
    #[test]
    fn settings_patch_distinguishes_missing_and_null() {
        let store = Store::load(crate::testtmp::dir("nullable-settings"));
        store.set_settings(Settings {
            lang: Some(Lang::Tr),
            output_dir: Some("output".into()),
            thumbs_width: Some(180),
            ..Settings::default()
        }).unwrap();
        let unchanged = store.update(serde_json::from_str("{}").unwrap()).unwrap();
        assert_eq!(unchanged.lang, Some(Lang::Tr));
        assert_eq!(unchanged.output_dir.as_deref(), Some("output"));
        assert_eq!(unchanged.thumbs_width, Some(180));

        let patch = serde_json::from_str(r#"{"lang":null,"outputDir":null,"thumbsWidth":null}"#).unwrap();
        let cleared = store.update(patch).unwrap();
        assert_eq!((cleared.lang, cleared.output_dir, cleared.thumbs_width), (None, None, None));
    }

    #[test]
    fn print_preferences_survive_reload_and_unrelated_updates() {
        let d = dir("print-preferences");
        let store = Store::load(d.clone());
        let patch = serde_json::from_str(r#"{"printPrinter":"Office","printColor":"mono"}"#).unwrap();
        store.update(patch).unwrap();
        store.update(serde_json::from_str(r#"{"theme":"dark"}"#).unwrap()).unwrap();

        let saved = serde_json::to_value(Store::load(d).settings()).unwrap();
        assert_eq!(saved["printPrinter"], "Office");
        assert_eq!(saved["printColor"], "mono");
        assert_eq!(saved["theme"], "dark");
    }

    #[test]
    fn markdown_preferences_survive_reload_and_unrelated_updates() {
        let d = dir("markdown-preferences");
        let store = Store::load(d.clone());
        let patch = serde_json::from_str(r#"{"markdown":{"paper":"letter","margin":"wide","size":"small","stripHeaders":false}}"#).unwrap();
        store.update(patch).unwrap();
        store.update(serde_json::from_str(r#"{"theme":"dark"}"#).unwrap()).unwrap();

        let saved = serde_json::to_value(Store::load(d).settings()).unwrap();
        assert_eq!(saved["markdown"]["paper"], "letter");
        assert_eq!(saved["markdown"]["stripHeaders"], false);
        assert_eq!(saved["theme"], "dark");
    }

    #[test]
    fn markdown_patches_merge_per_field_and_never_clear_others() {
        let store = Store::load(dir("markdown-merge"));
        store.update(serde_json::from_str(r#"{"markdown":{"stripHeaders":false}}"#).unwrap()).unwrap();
        store.update(serde_json::from_str(r#"{"markdown":{"margin":"wide"}}"#).unwrap()).unwrap();
        let m = store.update(serde_json::from_str(r#"{"markdown":{"size":"small"}}"#).unwrap()).unwrap().markdown.unwrap();
        assert_eq!((m.paper, m.margin.as_deref(), m.size.as_deref(), m.strip_headers), (None, Some("wide"), Some("small"), Some(false)));
    }

    #[test]
    fn markdown_fields_load_independently_and_old_files_still_load() {
        let d = dir("markdown-malformed");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("settings.json"), r#"{"theme":"dark","markdown":{"paper":"letter","margin":5,"size":"small","stripHeaders":"false"}}"#).unwrap();
        let s = Store::load(d).settings();
        let m = s.markdown.unwrap();
        assert_eq!((m.paper.as_deref(), m.margin, m.size.as_deref(), m.strip_headers), (Some("letter"), None, Some("small"), None));
        assert_eq!(s.theme, Theme::Dark);

        let old = dir("markdown-old");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("settings.json"), r#"{"theme":"dark"}"#).unwrap();
        assert_eq!(Store::load(old).settings().markdown, None);
    }

    #[test] fn update_fields_survive_reload_and_broken_ones_fall_back_alone() {
        let d = dir("update-fields");
        let want = Settings { update_consent: Some(false), update_last_check: Some(7), update_found: Some("1.2.0".into()), last_run_version: Some("1.1.0".into()), ..Settings::default() };
        Store::load(d.clone()).set_settings(want.clone()).unwrap();
        assert_eq!(Store::load(d.clone()).settings(), want);
        fs::write(d.join("settings.json"), r#"{"updateConsent":"evet","updateLastCheck":-1,"updateFound":"https://kotu","lastRunVersion":"1.1.0","theme":"dark"}"#).unwrap();
        let s = Store::load(d.clone()).settings();
        assert_eq!(s, Settings { theme: Theme::Dark, last_run_version: Some("1.1.0".into()), ..Settings::default() });
    }
    #[test] fn patch_changes_only_consent_among_update_fields() {
        let d = dir("update-patch");
        let store = Store::load(d);
        store.record(|s| { s.update_last_check = Some(5); s.update_found = Some("1.2.0".into()); s.last_run_version = Some("1.1.0".into()); }).unwrap();
        let patch: SettingsPatch = serde_json::from_str(r#"{"updateConsent":true,"updateLastCheck":99,"updateFound":"9.9.9","lastRunVersion":"0.1.0"}"#).unwrap();
        let s = store.update(patch).unwrap();
        assert_eq!((s.update_consent, s.update_last_check, s.update_found.as_deref(), s.last_run_version.as_deref()), (Some(true), Some(5), Some("1.2.0"), Some("1.1.0")));
        assert_eq!(store.update(SettingsPatch::default()).unwrap().update_consent, Some(true));
        store.record(|s| s.update_found = Some("1.2.0-uzun".into())).unwrap();
        assert_eq!(store.settings().update_found, None);
    }
    #[test] fn ocr_settings_default_survive_reload_and_fall_back_alone() {
        let d = dir("ocr-settings");
        let store = Store::load(d.clone());
        assert_eq!((store.settings().ocr_background, store.settings().ocr_lang), (true, Lang::Tr));
        store.update(serde_json::from_str(r#"{"ocrBackground":false,"ocrLang":"en"}"#).unwrap()).unwrap();
        store.update(serde_json::from_str(r#"{"theme":"dark"}"#).unwrap()).unwrap();
        let saved = Store::load(d.clone()).settings();
        assert_eq!((saved.ocr_background, saved.ocr_lang, saved.theme), (false, Lang::En, Theme::Dark));
        for (json, want) in [(r#"{"ocrBackground":"no","ocrLang":"en"}"#, (true, Lang::En)), (r#"{"ocrBackground":false,"ocrLang":"de"}"#, (false, Lang::Tr))] {
            fs::write(d.join("settings.json"), json).unwrap();
            let s = Store::load(d.clone()).settings();
            assert_eq!((s.ocr_background, s.ocr_lang), want);
        }
    }
    #[test] fn settings_survive_reload() {
        let d = dir("roundtrip");
        let want = Settings { theme: Theme::Dark, lang: Some(Lang::En), remember_history: false, open_links: false, ..Settings::default() };
        Store::load(d.clone()).set_settings(want.clone()).unwrap();
        assert_eq!(Store::load(d.clone()).settings(), want);
        assert!(!d.join("settings.json.tmp").exists());
    }
    #[test] fn light_surface_defaults_and_survives_reload() {
        let d = dir("lightsurf");
        let defaults = Store::load(d.clone()).settings();
        assert_eq!(defaults.theme, Theme::System);
        assert_eq!(defaults.light_surface, LightSurface::C);
        let want = Settings { light_surface: LightSurface::A, ..Settings::default() };
        Store::load(d.clone()).set_settings(want.clone()).unwrap();
        assert_eq!(Store::load(d.clone()).settings(), want);
        assert!(fs::read_to_string(d.join("settings.json")).unwrap().contains("\"lightSurface\": \"a\""));
    }
    #[test] fn missing_or_invalid_light_surface_loads_as_c_and_keeps_others() {
        let d = dir("lightsurf-compat");
        fs::create_dir_all(&d).unwrap();
        let mut prefs = serde_json::json!({"theme":"dark","lang":"en","rememberHistory":false});
        for value in [None, Some("current"), Some("unknown")] {
            if let Some(value) = value {
                prefs["lightSurface"] = serde_json::json!(value);
            }
            fs::write(d.join("settings.json"), prefs.to_string()).unwrap();
            let s = Store::load(d.clone()).settings();
            assert_eq!(s.light_surface, LightSurface::C);
            assert_eq!((s.theme, s.lang, s.remember_history), (Theme::Dark, Some(Lang::En), false));
        }
    }
    #[test]
    fn backdrop_defaults_and_survives_reload() {
        let d = dir("backdrop-roundtrip");
        let store = Store::load(d.clone());
        assert_eq!(store.settings().backdrop, Backdrop::Opaque);
        for (backdrop, name) in [(Backdrop::Acrylic, "acrylic"), (Backdrop::Opaque, "opaque")] {
            let want = Settings { backdrop, light_surface: LightSurface::C, ..Settings::default() };
            store.set_settings(want.clone()).unwrap();
            assert_eq!(Store::load(d.clone()).settings(), want);
            let json: serde_json::Value = serde_json::from_slice(&fs::read(d.join("settings.json")).unwrap()).unwrap();
            assert_eq!(json["backdrop"], name);
        }
    }

    #[test]
    fn missing_or_invalid_backdrop_keeps_other_settings() {
        let d = dir("backdrop-compat");
        fs::create_dir_all(&d).unwrap();
        let mut prefs = serde_json::json!({"theme":"dark", "lightSurface":"a", "lang":"en", "rememberHistory":false});
        for value in [None, Some(serde_json::json!("mica")), Some(serde_json::json!("unknown")), Some(serde_json::json!(42))] {
            if let Some(value) = value {
                prefs["backdrop"] = value;
            }
            fs::write(d.join("settings.json"), prefs.to_string()).unwrap();
            let settings = Store::load(d.clone()).settings();
            assert_eq!(settings.backdrop, Backdrop::Opaque);
            assert_eq!(settings.theme, Theme::Dark);
            assert_eq!(settings.light_surface, LightSurface::A);
            assert_eq!(settings.lang, Some(Lang::En));
            assert!(!settings.remember_history);
        }
    }

    #[test] fn settings_roundtrip_with_new_fields() {
        let d = dir("newfields");
        let want = Settings { output_mode: OutputMode::Fixed, output_dir: Some(r"D:\Çıktı".into()), pinned_tools: vec!["split".into(), "merge".into()], ..Settings::default() };
        Store::load(d.clone()).set_settings(want.clone()).unwrap();
        assert_eq!(Store::load(d.clone()).settings(), want);
        let json = fs::read_to_string(d.join("settings.json")).unwrap();
        assert!(json.contains("\"outputMode\": \"fixed\"") && json.contains("pinnedTools"));
    }
    #[test] fn old_settings_file_gets_defaults() {
        let d = dir("oldsettings"); fs::create_dir_all(&d).unwrap();
        fs::write(d.join("settings.json"), r#"{"theme":"dark","lang":"tr","rememberHistory":false,"openLinks":false}"#).unwrap();
        let s = Store::load(d).settings();
        assert_eq!((s.theme, s.remember_history, s.open_links), (Theme::Dark, false, false));
        assert_eq!((s.output_mode, s.output_dir, s.pinned_tools), (OutputMode::Ask, None, Vec::<String>::new()));
    }
    #[test] fn old_settings_file_gets_null_thumbs_width() {
        let d = dir("oldthumbs"); fs::create_dir_all(&d).unwrap();
        fs::write(d.join("settings.json"), r#"{"theme":"dark"}"#).unwrap();
        assert_eq!(Store::load(d.clone()).settings().thumbs_width, None);
        let want = Settings { thumbs_width: Some(150), ..Settings::default() };
        Store::load(d.clone()).set_settings(want.clone()).unwrap();
        assert_eq!(Store::load(d).settings(), want);
    }
    #[test] fn invalid_output_mode_falls_back_to_ask() {
        let d = dir("badmode"); fs::create_dir_all(&d).unwrap();
        fs::write(d.join("settings.json"), r#"{"outputMode":"nowhere","pinnedTools":["a"]}"#).unwrap();
        let s = Store::load(d).settings();
        assert_eq!(s.output_mode, OutputMode::Ask); assert_eq!(s.pinned_tools, vec!["a".to_string()]);
    }
    #[test] fn moved_resume_follows_saved_file() {
        let d = dir("moved"); let s = Store::load(d.clone());
        let (old, new) = (Path::new(r"C:\a.pdf"), Path::new(r"C:\b.pdf"));
        s.update_position(old, S, 7, 1.5, 0.25, true).unwrap();
        s.update_position(new, S, 2, 1.0, 0.0, false).unwrap(); // eski bir b.pdf kaydı ezilir
        s.update_position(old, S, 7, 1.5, 0.25, true).unwrap();
        let st2 = FileStamp { size: 99, mtime_ms: 5 };
        s.moved(old, new, st2);
        let r = s.recent(5);
        assert_eq!(r.len(), 1); assert_eq!(r[0].path, PathBuf::from(r"C:\b.pdf"));
        assert_eq!(Store::load(d).opened(new, st2), Some(Resume { page: 7, zoom: 1.5, offset_frac: 0.25, book: true }));
        s.moved(Path::new(r"C:\yok.pdf"), Path::new(r"C:\c.pdf"), st2); // kaydı olmayan taşınmaz
        assert_eq!(s.recent(5).len(), 1);
    }
    #[test] fn opened_then_resume_when_unchanged() {
        let d = dir("resume"); let s = Store::load(d.clone()); let p = Path::new(r"C:\Belgeler\rapor.pdf");
        assert_eq!(s.opened(p, S), None);
        s.update_position(p, S, 37, 1.5, 0.25, false).unwrap();
        assert_eq!(Store::load(d).opened(p, S), Some(Resume { page: 37, zoom: 1.5, offset_frac: 0.25, book: false }));
    }
    #[test] fn book_mode_round_trips_and_resets_on_new_stamp() {
        let d = dir("book"); let s = Store::load(d.clone()); let p = Path::new(r"C:\kitap.pdf");
        s.opened(p, S);
        s.update_position(p, S, 4, 1.5, 0.5, true).unwrap();
        assert_eq!(Store::load(d).opened(p, S), Some(Resume { page: 4, zoom: 1.5, offset_frac: 0.5, book: true }));
        assert_eq!(s.opened(p, FileStamp { size: 11, mtime_ms: 20 }), None); // damga değişti: kayıt sıfırlanır
        let e = &s.recent(1)[0]; assert!(!e.book);
    }
    #[test] fn old_history_without_book_fields_loads_with_defaults() {
        let d = dir("oldbook"); fs::create_dir_all(&d).unwrap();
        fs::write(d.join("history.json"), r#"{"version":1,"entries":[{"path":"C:\\a.pdf","page":3,"zoom":1.5,"offsetFrac":0.5,"size":10,"mtimeMs":20},
            {"path":"C:\\b.pdf","page":2,"zoom":1.0,"offsetFrac":0.0,"size":10,"mtimeMs":20}]}"#).unwrap();
        let s = Store::load(d);
        assert_eq!(s.recent(5).len(), 2);
        assert_eq!(s.opened(Path::new(r"C:\a.pdf"), S), Some(Resume { page: 3, zoom: 1.5, offset_frac: 0.5, book: false }));
    }
    #[test] fn old_history_with_cover_alone_loads() {
        let d = dir("oldcover"); fs::create_dir_all(&d).unwrap();
        fs::write(d.join("history.json"), r#"{"version":1,"entries":[{"path":"C:\\a.pdf","page":3,"zoom":1.5,"offsetFrac":0.5,"book":true,"coverAlone":false,"size":10,"mtimeMs":20}]}"#).unwrap();
        let s = Store::load(d);
        assert_eq!(s.recent(5).len(), 1);
        assert_eq!(s.opened(Path::new(r"C:\a.pdf"), S), Some(Resume { page: 3, zoom: 1.5, offset_frac: 0.5, book: true }));
    }
    #[test] fn book_settings_default_and_patch() {
        let d = dir("booksettings");
        let store = Store::load(d.clone());
        let s = store.settings();
        assert!(s.book_cover_alone); assert_eq!(s.book_gap, BookGap::Joined);
        let u = store.update(serde_json::from_str(r#"{"bookCoverAlone":false,"bookGap":"gap"}"#).unwrap()).unwrap();
        assert!(!u.book_cover_alone); assert_eq!(u.book_gap, BookGap::Gap);
        let r = Store::load(d).settings(); // yeniden yüklemede de korunur
        assert!(!r.book_cover_alone); assert_eq!(r.book_gap, BookGap::Gap);
    }
    #[test] fn changed_stamp_restarts_from_page_1() {
        let s = Store::load(dir("stamp")); let p = Path::new(r"C:\a.pdf");
        s.opened(p, S); s.update_position(p, S, 9, 2.0, 0.5, false).unwrap();
        assert_eq!(s.opened(p, FileStamp { size: 11, mtime_ms: 20 }), None);
        assert_eq!(s.recent(1)[0].page, 1);
    }
    #[test] fn path_comparison_ignores_case() {
        let s = Store::load(dir("case"));
        s.update_position(Path::new(r"D:\Belgeler\A.pdf"), S, 5, 1.0, 0.0, false).unwrap();
        assert_eq!(s.opened(Path::new(r"d:\belgeler\a.PDF"), S).map(|r| r.page), Some(5));
        assert_eq!(s.recent(5).len(), 1);
    }
    #[test] fn history_off_reads_and_writes_nothing() {
        let d = dir("off"); let s = Store::load(d.clone()); let p = Path::new(r"C:\a.pdf");
        s.update_position(p, S, 4, 1.0, 0.0, false).unwrap();
        s.set_settings(Settings { remember_history: false, ..Settings::default() }).unwrap();
        let before = fs::read(d.join("history.json")).unwrap();
        assert_eq!(s.opened(p, S), None);
        s.update_position(p, S, 8, 1.0, 0.0, false).unwrap();
        assert!(s.recent(5).is_empty());
        assert_eq!(fs::read(d.join("history.json")).unwrap(), before);
    }
    #[test] fn keeps_100_most_recent_first() {
        let s = Store::load(dir("trim"));
        for i in 0..105 { s.opened(&PathBuf::from(format!(r"C:\d{i}.pdf")), S); }
        let r = s.recent(200);
        assert_eq!(r.len(), HISTORY_MAX); assert_eq!(r[0].path, PathBuf::from(r"C:\d104.pdf"));
        assert_eq!(s.recent(5).len(), 5);
    }
    #[test] fn positions_are_sanitized() {
        let s = Store::load(dir("sanitize")); let p = Path::new(r"C:\a.pdf");
        s.update_position(p, S, 0, f32::NAN, 2.0, false).unwrap();
        assert_eq!(s.opened(p, S), Some(Resume { page: 1, zoom: 1.0, offset_frac: 1.0, book: false }));
        s.update_position(p, S, 3, 9.0, -1.0, false).unwrap();
        assert_eq!(s.opened(p, S), Some(Resume { page: 3, zoom: 4.0, offset_frac: 0.0, book: false }));
    }
    #[test] fn clear_history_removes_file() {
        let d = dir("clear"); let s = Store::load(d.clone());
        s.update_position(Path::new(r"C:\a.pdf"), S, 2, 1.0, 0.0, false).unwrap();
        s.clear_history().unwrap();
        assert!(!d.join("history.json").exists()); assert!(s.recent(5).is_empty());
        s.clear_history().unwrap();
    }
    #[test] fn stamp_reads_size_and_mtime() {
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/small.pdf");
        let st = stamp(&p).unwrap(); assert_eq!(st.size, fs::metadata(&p).unwrap().len()); assert!(st.mtime_ms > 0);
        assert!(stamp(Path::new(r"C:\yok\yok.pdf")).is_none());
    }
}
