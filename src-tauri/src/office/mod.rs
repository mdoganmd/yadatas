//! Office → PDF: yardımcı süreç protokolü, iş nesnesi ve çalıştırıcı.
pub mod detect;
pub mod helper;
pub mod job;
pub mod protocol;
pub mod runner;

/// Gerçek yardımcı: bu exe'nin `--office-helper` kipi.
pub fn helper_cmd() -> runner::HelperCmd {
    runner::HelperCmd {
        exe: std::env::current_exe().expect("exe path"),
        args: vec!["--office-helper".into()],
        allowed_images: ["WINWORD.EXE", "EXCEL.EXE", "POWERPNT.EXE"].map(String::from).into(),
    }
}
