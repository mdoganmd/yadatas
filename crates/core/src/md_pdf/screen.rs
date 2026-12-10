//! Okuma görünümü: aynı Markdown yayıcısının ekran kipi, resim önbelleği ve bağlantı çözümü.
use super::markdown::markdown_to_html_screen;
use super::paths::{checked_dir, decide, Decision, drive_is_remote, resolve_path, RealFs};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MdHeading {
    pub level: u8,
    pub text: String,
    pub id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MdImage {
    /// HTML'deki `img/N` adı.
    pub name: String,
    pub key: String,
    pub mime: &'static str,
}

#[derive(Clone, Debug, Default)]
pub struct MdScreen {
    pub html: String,
    pub headings: Vec<MdHeading>,
    pub images: Vec<MdImage>,
    pub web_images: u32,
    pub failed_images: u32,
}

/// `md_dir` yoksa (adsız belge) yerel resim ve göreli bağlantı çözülmez.
pub fn markdown_screen(text: &str, md_dir: Option<&Path>) -> MdScreen {
    match markdown_to_html_screen(text, md_dir) {
        Ok(doc) => MdScreen { html: doc.html, headings: doc.headings, images: doc.screen_images, web_images: doc.web_images, failed_images: doc.failed_images },
        Err(_) => MdScreen::default(),
    }
}

/// Yüzde kodlaması çözüldükten sonra da sürücüsüz, köksüz ve engelsiz göreli yol mu?
fn relative_path(path: &str) -> Option<()> {
    if path.is_empty() || path.starts_with(['/', '\\']) || path.contains(':') {
        return None;
    }
    matches!(decide(path), Decision::Path(p) if p.drive.is_none() && !p.rooted).then_some(())
}

/// `link_allowed` + göreli yerel yollar; mutlak/UNC/şemalı her şey reddedilir.
pub(crate) fn link_allowed_screen(dest: &str) -> bool {
    if super::markdown::link_allowed(dest) {
        return true;
    }
    let d = dest.trim();
    !d.is_empty() && !d.chars().any(char::is_control) && relative_path(d.split('#').next().unwrap_or("")).is_some()
}

pub(crate) fn sniff_mime(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if b.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if b.starts_with(b"GIF8") {
        Some("image/gif")
    } else if b.len() >= 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        Some("image/webp")
    } else if b.starts_with(b"BM") && b.get(14..18).is_some_and(|v| matches!(u32::from_le_bytes([v[0], v[1], v[2], v[3]]), 12 | 40 | 52 | 56 | 64 | 108 | 124)) {
        Some("image/bmp")
    } else {
        None
    }
}

/// Toplam bayt sınırı; dolunca en eski atılır.
const CACHE_LIMIT: usize = 200 * 1024 * 1024;

struct Cache {
    map: BTreeMap<String, (Vec<u8>, &'static str, u64)>,
    total: usize,
    seq: u64,
}

static CACHE: Mutex<Cache> = Mutex::new(Cache { map: BTreeMap::new(), total: 0, seq: 0 });

fn cache() -> std::sync::MutexGuard<'static, Cache> {
    CACHE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Erişilen kayıt en yeni sayılır (en eski atılır).
fn touch<T>(key: &str, f: impl FnOnce(&(Vec<u8>, &'static str, u64)) -> T) -> Option<T> {
    let mut c = cache();
    c.seq += 1;
    let seq = c.seq;
    c.map.get_mut(key).map(|e| {
        e.2 = seq;
        f(e)
    })
}

pub(crate) fn cache_mime(key: &str) -> Option<&'static str> {
    touch(key, |e| e.1)
}

pub(crate) fn cache_put(key: &str, bytes: Vec<u8>, mime: &'static str) {
    let mut c = cache();
    if bytes.len() > CACHE_LIMIT {
        return;
    }
    if let Some(old) = c.map.remove(key) {
        c.total -= old.0.len();
    }
    while c.total + bytes.len() > CACHE_LIMIT {
        let Some(oldest) = c.map.iter().min_by_key(|(_, e)| e.2).map(|(k, _)| k.clone()) else { break };
        if let Some(old) = c.map.remove(&oldest) {
            c.total -= old.0.len();
        }
    }
    c.seq += 1;
    let seq = c.seq;
    c.total += bytes.len();
    c.map.insert(key.to_owned(), (bytes, mime, seq));
}

/// `MdImage.key` ile resmin baytları ve türü; önbellekten atılmışsa `None`.
pub fn md_image_bytes(key: &str) -> Option<(Vec<u8>, &'static str)> {
    touch(key, |e| (e.0.clone(), e.1))
}

/// Bağlantı hedefi başka bir belge ise yerel yolu; değilse `None`. Dosyanın varlığı denetlenir (yoksa `None`).
pub fn resolve_md_link(md_dir: Option<&Path>, href: &str) -> Option<PathBuf> {
    let dir = md_dir?;
    let h = href.trim();
    let path = h.split('#').next().unwrap_or("");
    relative_path(path)?;
    let base = checked_dir(&RealFs, dir, &drive_is_remote)?;
    let resolved = resolve_path(&RealFs, Some(&base), path, &drive_is_remote).ok()?;
    let ext = resolved.extension()?.to_string_lossy().to_ascii_lowercase();
    (matches!(ext.as_str(), "md" | "markdown" | "pdf" | "udf") && resolved.is_file()).then_some(resolved)
}
