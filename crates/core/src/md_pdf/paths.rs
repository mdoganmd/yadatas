//! Markdown resim yolu kuralları. Karar önce yol dizgileri üzerinde, dosya sistemine dokunmadan verilir; `canonicalize`
//! ağ yolunu açabileceği için hiç kullanılmaz. Bileşenler tek tek `symlink_metadata`/`read_link` ile yürünür.
use super::story::percent_decode;
use crate::names::is_reserved_device;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ImageRef {
    Local(PathBuf),
    Web,
    Blocked,
    Missing,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Parsed {
    pub drive: Option<char>,
    /// Sürücüsüz `\a.png` biçimi.
    pub rooted: bool,
    pub comps: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Decision {
    Web,
    Blocked,
    Path(Parsed),
}

const MAX_LINK_DEPTH: u32 = 16;
/// Bileşen ziyaretleri toplamı (bağlantı çoğalması ağacı için); aşılırsa Blocked.
const MAX_STEPS: u32 = 4096;

/// Dizgi `X:\` ile mi başlıyor (harf, iki nokta, ters bölü)?
fn drive_prefix(s: &str) -> Option<char> {
    let b = s.as_bytes();
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\').then(|| b[0] as char)
}

fn is_device_name(c: &str) -> bool {
    let head = c.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    is_reserved_device(&c.replace(['¹', '²', '³'], "1")) || head == "CONIN$" || head == "CONOUT$"
}

/// Ham yol dizgisi (URL işlemi yok) için karar; `/` ve `\` eşdeğerdir.
pub(crate) fn classify_path(raw: &str) -> Decision {
    let mut path = raw.replace('/', "\\");
    // NT ad alanı öneki (`\??\UNC\…`) hiçbir zaman yerel dosya değildir.
    if path.starts_with(r"\??\") {
        return Decision::Blocked;
    }
    if let Some(rest) = path.strip_prefix("\\\\?\\") {
        // Yalnız `\\?\C:\…` serbest; UNC, GLOBALROOT, Volume{…} ve ötesi engelli.
        if drive_prefix(rest).is_none() {
            return Decision::Blocked;
        }
        path = rest.to_owned();
    } else if path.starts_with("\\\\") {
        // UNC, `\\.\`, `\\localhost\c$`.
        return Decision::Blocked;
    }
    let mut drive = None;
    let mut body = path.as_str();
    if path.as_bytes().get(1) == Some(&b':') && path.as_bytes()[0].is_ascii_alphabetic() {
        // `C:a.png` sürücüye göreli: sürücünün o anki klasörüne bağlıdır.
        let Some(d) = drive_prefix(&path) else { return Decision::Blocked };
        drive = Some(d);
        body = &path[2..];
    }
    // Sürücü dışında iki nokta: akış adı (`a.png:x`) ya da tanınmayan şema.
    if body.contains(':') {
        return Decision::Blocked;
    }
    let rooted = drive.is_none() && body.starts_with('\\');
    let comps: Vec<String> = body.split('\\').filter(|c| !c.is_empty() && *c != ".").map(str::to_owned).collect();
    if comps.iter().any(|c| is_device_name(c)) {
        return Decision::Blocked;
    }
    Decision::Path(Parsed { drive, rooted, comps })
}

/// `?sorgu` ve `#parça` kesilir (`%23` ile yazılan `#` korunur); `\?\` / `//?/` ön ekindeki `?` sayılmaz.
fn strip_qf(s: &str) -> &str {
    let b = s.as_bytes();
    let sep = |c: u8| c == b'/' || c == b'\\';
    if s.starts_with(r"\??\") || s.starts_with("/??/") {
        return s;
    }
    let skip = (2..b.len().min(10)).find(|&i| b[i] == b'?' && sep(b[i - 1]) && sep(b[i - 2]) && b.get(i + 1).is_some_and(|&c| sep(c))).map_or(0, |i| i + 1);
    match s[skip..].find(['?', '#']) {
        Some(i) => &s[..skip + i],
        None => s,
    }
}

/// Markdown'daki `src` için karar: URL biçimleri çözülür, sonra `classify_path`.
pub(crate) fn decide(src: &str) -> Decision {
    let s = src.trim();
    let lower = s.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return Decision::Web;
    }
    if !lower.starts_with("file:") {
        return classify_path(&percent_decode(strip_qf(s)));
    }
    let rest = percent_decode(strip_qf(&s[5..]));
    let path = match rest.strip_prefix("//") {
        Some(after) => {
            // Boş olmayan host (`localhost` dahil) engelli; `file:////sunucu/…` boş host + UNC yoludur.
            if !after.starts_with(['/', '\\']) {
                return Decision::Blocked;
            }
            after
        }
        None => &rest,
    };
    // `file:///\\?\C:\…`: host ayrıldıktan sonra kalan tek `/` doğrudan `\\?\` önekinin önündedir.
    let path = match path.strip_prefix('/') {
        Some(inner) if inner.starts_with(r"\\?\") || inner.starts_with("//?/") => inner,
        _ => path,
    };
    let b = path.as_bytes();
    let path = if b.len() >= 3 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b':' { &path[1..] } else { path };
    classify_path(path)
}

/// `\Device\HarddiskVolume3` gibi yerel birim aygıtı mı? `\??\UNC\…`, yönlendirici ve bilinmeyen hedefler yerel sayılmaz.
/// `\??\X:\dizin` (subst) başka bir sürücü harfine bakar; `lookup` harfin aygıt hedefini verir (testte enjekte edilir).
pub(crate) fn alias_is_local(target: &str, lookup: &dyn Fn(char) -> Option<String>, depth: u32) -> bool {
    if depth > 4 {
        return false;
    }
    let t = target.trim_end_matches('\0');
    if let Some(rest) = t.strip_prefix(r"\??\") {
        let b = rest.as_bytes();
        return b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && lookup(b[0] as char).is_some_and(|inner| alias_is_local(&inner, lookup, depth + 1));
    }
    let lower = t.to_ascii_lowercase();
    ["\\device\\harddiskvolume", "\\device\\harddisk", "\\device\\cdrom", "\\device\\floppy", "\\device\\ramdisk", "\\device\\volume"]
        .iter()
        .any(|p| lower.starts_with(p))
}

#[cfg(windows)]
fn dos_device_target(letter: char) -> Option<String> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn QueryDosDeviceW(name: *const u16, target: *mut u16, max: u32) -> u32;
    }
    let name: Vec<u16> = format!("{}:", letter.to_ascii_uppercase()).encode_utf16().chain([0]).collect();
    let mut buf = vec![0u16; 1024];
    // Ad NUL ile biter; arabellek uzunluğu `max` ile aynıdır. Dönüş: yazılan UTF-16 birimi sayısı (0 = hata).
    let n = unsafe { QueryDosDeviceW(name.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 {
        return None;
    }
    // Çok dizgili sonuçta ilk kayıt geçerli eşlemedir.
    let first = buf[..n].split(|&c| c == 0).next()?;
    Some(String::from_utf16_lossy(first))
}

/// Ağ sürücüsü (`GetDriveTypeW`) ya da yerel olmayan aygıt takma adı (`QueryDosDeviceW`; ör. `\??\UNC\…`) mı?
#[cfg(windows)]
pub(crate) fn drive_is_remote(letter: char) -> bool {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDriveTypeW(root: *const u16) -> u32;
    }
    const DRIVE_REMOTE: u32 = 4;
    let root: Vec<u16> = format!("{}:\\", letter.to_ascii_uppercase()).encode_utf16().chain([0]).collect();
    // Kök dizgisi NUL ile biter ve çağrı boyunca geçerlidir.
    if unsafe { GetDriveTypeW(root.as_ptr()) } == DRIVE_REMOTE {
        return true;
    }
    // Hedef bilinemezse güvenli taraf: uzak say.
    !dos_device_target(letter).is_some_and(|t| alias_is_local(&t, &dos_device_target, 0))
}

#[cfg(not(windows))]
pub(crate) fn drive_is_remote(_letter: char) -> bool {
    false
}

/// Yürüyüşte bir bileşenin durumu.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Entry {
    Missing,
    Plain,
    /// Sembolik bağlantı ya da kavşak; hedef dizgisi.
    Link(PathBuf),
    /// Çevrimdışı/bulut yer tutucusu ya da tanınmayan yeniden yönlendirme: izlenmez, altına bakılmaz.
    Blocked,
}

pub(crate) trait LinkFs {
    fn stat(&self, path: &Path) -> Entry;
}

pub(crate) struct RealFs;

/// OneDrive vb. çevrimdışı dosyalar okununca ağdan iner: RECALL_ON_DATA_ACCESS, RECALL_ON_OPEN, OFFLINE.
pub fn is_offline(attrs: u32) -> bool {
    attrs & (0x0040_0000 | 0x0004_0000 | 0x0000_1000) != 0
}

impl LinkFs for RealFs {
    fn stat(&self, path: &Path) -> Entry {
        let Ok(meta) = fs::symlink_metadata(path) else { return Entry::Missing };
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            let attrs = meta.file_attributes();
            if is_offline(attrs) {
                return Entry::Blocked;
            }
            // Yeniden yönlendirme noktası olup sembolik bağlantı/kavşak olmayan her şey (bulut yer tutucusu vb.).
            if attrs & 0x400 != 0 && !meta.file_type().is_symlink() {
                return Entry::Blocked;
            }
        }
        if !meta.file_type().is_symlink() {
            return Entry::Plain;
        }
        fs::read_link(path).map_or(Entry::Missing, Entry::Link)
    }
}

struct Walker<'a> {
    fs: &'a dyn LinkFs,
    remote: &'a dyn Fn(char) -> bool,
    steps: u32,
}

impl Walker<'_> {
    /// Bileşenleri yürür; her bağlantının hedefi önce dizge olarak denetlenir.
    fn walk(&mut self, mut cur: PathBuf, comps: &[String], depth: u32) -> Result<PathBuf, ImageRef> {
        if depth > MAX_LINK_DEPTH {
            return Err(ImageRef::Blocked);
        }
        for c in comps {
            self.steps += 1;
            if self.steps > MAX_STEPS {
                return Err(ImageRef::Blocked);
            }
            if c == ".." {
                cur.pop();
                continue;
            }
            let parent = cur.clone();
            cur.push(c);
            let target = match self.fs.stat(&cur) {
                Entry::Missing => return Err(ImageRef::Missing),
                Entry::Blocked => return Err(ImageRef::Blocked),
                Entry::Plain => continue,
                Entry::Link(t) => t,
            };
            let Decision::Path(t) = classify_path(&target.to_string_lossy()) else { return Err(ImageRef::Blocked) };
            let start = match t.drive {
                Some(d) if (self.remote)(d) => return Err(ImageRef::Blocked),
                Some(d) => PathBuf::from(format!("{d}:\\")),
                None if t.rooted => return Err(ImageRef::Blocked),
                None => parent,
            };
            cur = self.walk(start, &t.comps, depth + 1)?;
        }
        Ok(cur)
    }
}

/// `.md` klasörünü belge başına bir kez aynı yürüyüşten geçirir. `None`: ağ paylaşımı ya da ağa giden bağlantı; göreli resimler engellenir.
pub(crate) fn checked_dir(fs: &dyn LinkFs, md_dir: &Path, remote: &dyn Fn(char) -> bool) -> Option<PathBuf> {
    let abs = std::path::absolute(md_dir).unwrap_or_else(|_| md_dir.to_path_buf());
    let Decision::Path(p) = classify_path(&abs.to_string_lossy()) else { return None };
    let d = p.drive?;
    if remote(d) {
        return None;
    }
    let mut w = Walker { fs, remote, steps: 0 };
    match w.walk(PathBuf::from(format!("{d}:\\")), &p.comps, 0) {
        Ok(real) => Some(real),
        // Klasör yoksa (ör. sınama) resimler zaten Missing olur.
        Err(ImageRef::Missing) => Some(abs),
        Err(_) => None,
    }
}

/// Yürüyüşün sonucu: dosya sistemine sorulmadan bulunan yol (var olup olmadığı `fs` ile bilinir).
pub(crate) fn resolve_path(fs: &dyn LinkFs, base: Option<&Path>, src: &str, remote: &dyn Fn(char) -> bool) -> Result<PathBuf, ImageRef> {
    let parsed = match decide(src) {
        Decision::Web => return Err(ImageRef::Web),
        Decision::Blocked => return Err(ImageRef::Blocked),
        Decision::Path(p) => p,
    };
    if parsed.comps.is_empty() {
        return Err(ImageRef::Missing);
    }
    let start = match parsed.drive {
        Some(d) if remote(d) => return Err(ImageRef::Blocked),
        Some(d) => PathBuf::from(format!("{d}:\\")),
        // Sürücüsüz `\a.png` web kökü gibi bir anlam taşır; yerel dosya sayılmaz.
        None if parsed.rooted => return Err(ImageRef::Missing),
        None => match base {
            Some(b) => b.to_path_buf(),
            None => return Err(ImageRef::Blocked),
        },
    };
    Walker { fs, remote, steps: 0 }.walk(start, &parsed.comps, 0)
}

fn finish(path: PathBuf) -> ImageRef {
    let Ok(meta) = fs::metadata(&path) else { return ImageRef::Missing };
    if !meta.is_file() {
        return ImageRef::Missing;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if is_offline(meta.file_attributes()) {
            return ImageRef::Blocked;
        }
    }
    ImageRef::Local(path)
}

/// `base`: `checked_dir` sonucu.
pub(crate) fn resolve_in(base: Option<&Path>, src: &str, remote: &dyn Fn(char) -> bool) -> ImageRef {
    match resolve_path(&RealFs, base, src, remote) {
        Ok(p) => finish(p),
        Err(r) => r,
    }
}

/// Sürücü türü sorgusu `remote` ile verilir (testte sahte ağ sürücüsü).
#[cfg(test)]
pub(crate) fn resolve_image_with(md_dir: &Path, src: &str, remote: &dyn Fn(char) -> bool) -> ImageRef {
    resolve_in(checked_dir(&RealFs, md_dir, remote).as_deref(), src, remote)
}

#[cfg(test)]
pub(crate) fn resolve_image(md_dir: &Path, src: &str) -> ImageRef {
    resolve_image_with(md_dir, src, &drive_is_remote)
}
