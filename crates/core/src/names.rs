//! Çıktı dosya adları: çakışmayan yol ve bölüm adları.
use std::path::{Path, PathBuf};

/// `stem.pdf`; varsa `stem (2).pdf`, `stem (3).pdf` …
pub fn unique_path(dir: &Path, stem: &str) -> PathBuf {
    output_paths(dir, stem, ".pdf")
        .find(|p| !p.exists())
        .expect("u32 range is not exhausted")
}

pub(crate) fn unique_path_with_extension(dir: &Path, stem: &str, ending: &str, extension: &str) -> PathBuf {
    conversion_paths(dir, stem, ending, extension)
        .find(|p| p.symlink_metadata().is_err())
        .expect("u32 range is not exhausted")
}

pub(crate) fn output_paths<'a>(dir: &'a Path, stem: &'a str, extension: &'a str) -> impl Iterator<Item = PathBuf> + 'a {
    numbered_paths(dir, move |suffix| format!("{stem}{suffix}{extension}"))
}

pub(crate) fn conversion_paths<'a>(
    dir: &'a Path, stem: &'a str, ending: &'a str, extension: &'a str,
) -> impl Iterator<Item = PathBuf> + 'a {
    numbered_paths(dir, move |suffix| {
        // Windows bileşen uzunluğunu UTF-16 birimleriyle sayar.
        let mut space = 200 - ending.len() - suffix.len() - extension.len();
        let mut stem: String = stem.chars().take_while(|c| {
            if c.len_utf16() > space {
                return false;
            }
            space -= c.len_utf16();
            true
        }).collect();
        let guard = if is_reserved_device(&stem.replace(['¹', '²', '³'], "1")) {
            if space == 0 {
                stem.pop();
            }
            "_"
        } else {
            ""
        };
        let stem = stem.trim_end_matches(['.', ' ']);
        format!("{guard}{stem}{ending}{suffix}{extension}")
    })
}

fn numbered_paths<'a>(dir: &'a Path, name: impl Fn(&str) -> String + 'a) -> impl Iterator<Item = PathBuf> + 'a {
    std::iter::once(String::new())
        .chain((2u32..).map(|n| format!(" ({n})")))
        .map(move |suffix| dir.join(name(&suffix)))
}

pub fn is_reserved_device(stem: &str) -> bool {
    let head = stem.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let b = head.as_bytes();
    matches!(head.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (b.len() == 4 && (head.starts_with("COM") || head.starts_with("LPT")) && (b'1'..=b'9').contains(&b[3]))
}

pub fn is_invalid_name_char(c: char) -> bool {
    c.is_control() || "<>:\"/\\|?*".contains(c)
}

/// `pages` 1 tabanlı sayfa numaralarıdır. Ardışık aralık `ad_1-3`, tek sayfa `ad_5`, dağınık `ad_5-6-12`;
/// beşten çok dağınık sayfa `ad_secili`.
pub fn part_stem(base: &str, pages: &[u32]) -> String {
    localized_part_stem(base, pages, false)
}

pub(crate) fn localized_part_stem(base: &str, pages: &[u32], english_names: bool) -> String {
    let mut p = pages.to_vec();
    p.sort_unstable();
    p.dedup();
    let selected = || format!("{base}_{}", if english_names { "selected" } else { "secili" });
    let (Some(first), Some(last)) = (p.first(), p.last()) else { return selected() };
    if p.len() == 1 {
        return format!("{base}_{first}");
    }
    if (last - first) as usize == p.len() - 1 {
        return format!("{base}_{first}-{last}");
    }
    if p.len() > 5 {
        return selected();
    }
    let joined: Vec<_> = p.iter().map(u32::to_string).collect();
    format!("{base}_{}", joined.join("-"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserved_name_guard_fits_conversion_component_limit() {
        let stem = format!("CON.{}", "😀".repeat(100));
        for (path, suffix) in conversion_paths(Path::new("."), &stem, "", ".pdf")
            .take(2)
            .zip([".pdf", " (2).pdf"])
        {
            let name = path.file_name().unwrap().to_str().unwrap();
            assert!(name.starts_with("_CON."));
            assert!(name.ends_with(suffix));
            assert!(name.encode_utf16().count() <= 200);
        }
    }

    #[test]
    fn english_part_names() {
        assert_eq!(localized_part_stem("report", &[1], true), "report_1");
        assert_eq!(localized_part_stem("report", &[1, 2, 3], true), "report_1-3");
        assert_eq!(localized_part_stem("report", &[5, 6, 12], true), "report_5-6-12");
        assert_eq!(localized_part_stem("report", &[1, 3, 5, 7, 9, 11], true), "report_selected");
    }

    #[test]
    fn names_unique_and_parts() {
        let d = std::env::temp_dir().join("app-1c1-names");
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(unique_path(&d, "a"), d.join("a.pdf"));
        std::fs::write(d.join("a.pdf"), b"x").unwrap();
        assert_eq!(unique_path(&d, "a"), d.join("a (2).pdf"));
        std::fs::write(d.join("a (2).pdf"), b"x").unwrap();
        assert_eq!(unique_path(&d, "a"), d.join("a (3).pdf"));
        std::fs::remove_dir_all(&d).unwrap();

        assert_eq!(part_stem("rapor", &[1, 2, 3]), "rapor_1-3");
        assert_eq!(part_stem("rapor", &[5]), "rapor_5");
        assert_eq!(part_stem("rapor", &[5, 6, 12]), "rapor_5-6-12");
        assert_eq!(part_stem("rapor", &[1, 3, 5, 7, 9, 11]), "rapor_secili");
    }
}
