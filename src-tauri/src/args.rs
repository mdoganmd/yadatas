use std::path::{Path, PathBuf};

#[derive(Debug, Default, Clone)]
pub struct Args {
    pub file: Option<PathBuf>,
    pub perf_log: Option<PathBuf>,
    pub data_dir: Option<PathBuf>,
    /// Yalnız deneme derlemesi: güncelleme denemesinin ayar dosyası.
    #[cfg(debug_assertions)]
    pub update_test: Option<PathBuf>,
}

/// `args[0]` program adıdır. Uzantısı `.pdf`, `.udf`, `.md` ya da `.markdown` olan ilk argüman dosyadır; `--perf-log <yol>` ölçüm çıktısının, `--data-dir <yol>` veri klasörünün yeridir.
/// Bayrağın değeri `--` ile başlıyorsa değer verilmemiş sayılır ve o argüman bayrak olarak işlenir.
pub fn parse_args(args: Vec<String>) -> Args {
    let mut out = Args::default();
    let mut it = args.into_iter().skip(1).peekable();
    while let Some(a) = it.next() {
        #[cfg(debug_assertions)]
        if let Some(v) = a.strip_prefix("--update-test=") {
            out.update_test = Some(v).filter(|v| !v.is_empty()).map(PathBuf::from);
            continue;
        }
        if a == "--perf-log" || a == "--data-dir" {
            let value = it.next_if(|v| !v.starts_with("--")).filter(|v| !v.is_empty()).map(PathBuf::from);
            if a == "--perf-log" { out.perf_log = value } else { out.data_dir = value }
        } else if let Some(v) = a.strip_prefix("--perf-log=") {
            out.perf_log = Some(v).filter(|v| !v.is_empty()).map(PathBuf::from); // msedgedriver (e2e) yalnız `--bayrak=değer` biçimini iletir
        } else if let Some(v) = a.strip_prefix("--data-dir=") {
            out.data_dir = Some(v).filter(|v| !v.is_empty()).map(PathBuf::from);
        } else if out.file.is_none() && { let a = a.to_lowercase(); a.ends_with(".pdf") || a.ends_with(".udf") || a.ends_with(".md") || a.ends_with(".markdown") } {
            out.file = Some(PathBuf::from(a));
        }
    }
    out
}

/// Komut satırından gelen Markdown dosyası (önden yükleme yok; ön yüz açar).
pub fn is_markdown(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("md") || e.eq_ignore_ascii_case("markdown"))
}

/// `file` göreliyse `cwd` ile birleştirir; mutlaksa aynen döner.
pub fn resolve_against(cwd: &Path, file: PathBuf) -> PathBuf {
    if file.is_absolute() { file } else { cwd.join(file) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(debug_assertions)]
    #[test] fn update_test_flag_is_read() {
        let a = parse_args(["PDF.exe", r"--update-test=D:\d\u.json", "a.pdf"].map(String::from).to_vec());
        assert_eq!(a.update_test.as_deref(), Some(Path::new(r"D:\d\u.json")));
        assert_eq!(a.file.as_deref(), Some(Path::new("a.pdf")));
    }
    #[test] fn parses_file_and_perf_log() {
        let a = parse_args([r"PDF.exe", r"C:\a b\ğ.pdf", "--perf-log", "o.json"].map(String::from).to_vec());
        assert_eq!(a.file.as_deref(), Some(std::path::Path::new(r"C:\a b\ğ.pdf")));
        assert_eq!(a.perf_log.as_deref(), Some(std::path::Path::new("o.json")));
    }
    #[test] fn args_accept_udf() {
        assert!(parse_args(["Yadatas.exe", r"C:\a\b.UDF"].map(String::from).to_vec()).file.is_some());
    }
    #[test] fn args_accept_markdown() {
        let a = parse_args(["Yadatas.exe", r"C:\a\n.MD"].map(String::from).to_vec());
        assert!(a.file.as_deref().is_some_and(is_markdown));
    }
    #[test] fn no_args() { let a = parse_args(vec!["PDF.exe".into()]); assert!(a.file.is_none() && a.perf_log.is_none()); }
    #[test] fn ignores_unknown_flags_and_non_pdf() {
        let a = parse_args(["PDF.exe", "--x", "notlar.txt"].map(String::from).to_vec());
        assert!(a.file.is_none());
    }
    #[test] fn perf_log_without_value_is_ignored() { assert!(parse_args(["PDF.exe", "--perf-log"].map(String::from).to_vec()).perf_log.is_none()); }
    #[test] fn extension_is_case_insensitive_and_perf_value_is_not_the_file() {
        let a = parse_args(["PDF.exe", "--perf-log", "o.pdf", "A.PDF"].map(String::from).to_vec());
        assert_eq!(a.file.as_deref(), Some(std::path::Path::new("A.PDF")));
    }
    #[test] fn flag_value_that_is_a_flag_is_ignored() {
        let a = parse_args(["PDF.exe", "--perf-log", "--data-dir", r"D:\veri"].map(String::from).to_vec());
        assert!(a.perf_log.is_none());
        assert_eq!(a.data_dir.as_deref(), Some(Path::new(r"D:\veri")));
    }
    #[test] fn equals_form_for_data_dir_and_perf_log() {
        let a = parse_args(["PDF.exe", r"--data-dir=D:\veri klasörü ğ", r"--perf-log=C:\iş yeri\o.json"].map(String::from).to_vec());
        assert_eq!(a.data_dir.as_deref(), Some(Path::new(r"D:\veri klasörü ğ")));
        assert_eq!(a.perf_log.as_deref(), Some(Path::new(r"C:\iş yeri\o.json")));
        assert!(a.file.is_none());
    }
    #[test] fn empty_value_means_not_given() {
        for args in [vec!["PDF.exe", "--data-dir=", "--perf-log="], vec!["PDF.exe", "--data-dir", "", "--perf-log", ""]] {
            let a = parse_args(args.into_iter().map(String::from).collect());
            assert!(a.data_dir.is_none() && a.perf_log.is_none());
        }
    }
    #[test] fn data_dir_without_value_is_ignored() { assert!(parse_args(["PDF.exe", "--data-dir"].map(String::from).to_vec()).data_dir.is_none()); }
    #[test] fn relative_file_resolves_against_cwd() {
        assert_eq!(resolve_against(Path::new(r"C:\iş yeri"), PathBuf::from(r"alt\a.pdf")), PathBuf::from(r"C:\iş yeri\alt\a.pdf"));
    }
    #[test] fn absolute_file_is_kept() {
        assert_eq!(resolve_against(Path::new(r"C:\x"), PathBuf::from(r"D:\b.pdf")), PathBuf::from(r"D:\b.pdf"));
    }
}
