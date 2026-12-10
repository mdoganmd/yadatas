//! Office uygulamalarının kurulu olup olmadığı: yalnız kayıt defterine bakar, Office başlatılmaz.
use windows::core::HSTRING;
use windows::Win32::System::Registry::{RegCloseKey, RegOpenKeyExW, HKEY, HKEY_CLASSES_ROOT, KEY_READ};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OfficeApps {
    pub word: bool,
    pub excel: bool,
    pub powerpoint: bool,
}

fn registered(prog_id: &str) -> bool {
    let mut key = HKEY::default();
    // SAFETY: anahtar adı çağrı boyunca yaşar; açılan anahtar hemen kapatılır.
    unsafe {
        let ok = RegOpenKeyExW(HKEY_CLASSES_ROOT, &HSTRING::from(format!(r"{prog_id}\CLSID")), None, KEY_READ, &mut key).is_ok();
        if ok {
            let _ = RegCloseKey(key);
        }
        ok
    }
}

pub fn detect() -> OfficeApps {
    OfficeApps {
        word: registered("Word.Application"),
        excel: registered("Excel.Application"),
        powerpoint: registered("PowerPoint.Application"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reg_has(prog_id: &str) -> bool {
        std::process::Command::new("reg")
            .args(["query", &format!(r"HKCR\{prog_id}\CLSID")])
            .output()
            .unwrap()
            .status
            .success()
    }

    #[test]
    fn detect_matches_registry() {
        let d = detect();
        assert_eq!(d.word, reg_has("Word.Application"));
        assert_eq!(d.excel, reg_has("Excel.Application"));
        assert_eq!(d.powerpoint, reg_has("PowerPoint.Application"));
        // Bu bilgisayarda Office 2021 kurulu.
        assert!(d.word && d.excel && d.powerpoint, "{d:?}");
    }
}
