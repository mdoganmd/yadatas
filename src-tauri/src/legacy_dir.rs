//! Eski iç kimlikten (dev.pdfapp.placeholder) yeni ayar klasörüne, eksik dosyaları dolduran taşıma.
use std::fs;
use std::io;
use std::path::Path;

const ESKI_AD: &str = "dev.pdfapp.placeholder";
const ISARET: &str = ".eski-ayarlar-tasindi";
const GECICI_SON: &str = ".tasima-tmp";

// Önceki yarım denemeden kalan geçici kopyalar; gerçek adı taşımadıkları için güvenle silinir.
fn artik_sil(dir: &Path) -> io::Result<()> {
    for girdi in fs::read_dir(dir)? {
        let girdi = girdi?;
        let yol = girdi.path();
        let tur = girdi.file_type()?;
        if tur.is_dir() {
            artik_sil(&yol)?;
        } else if tur.is_file() && girdi.file_name().to_string_lossy().ends_with(GECICI_SON) {
            fs::remove_file(&yol)?;
        }
    }
    Ok(())
}

// Dosya hedefte yoksa önce geçici adla kopyalanır, sonra adlandırılır: yarım dosya gerçek adı taşımaz.
fn doldur(kaynak: &Path, hedef: &Path, ust_duzey: bool, say: &mut usize) -> io::Result<()> {
    fs::create_dir_all(hedef)?;
    for girdi in fs::read_dir(kaynak)? {
        let girdi = girdi?;
        let ad = girdi.file_name();
        let yol = girdi.path();
        // Bağlantılar (symlink/junction) atlanır: dışarı taşma ve döngü olmasın.
        let tur = fs::symlink_metadata(&yol)?.file_type();
        if tur.is_symlink() {
            continue;
        }
        let hedef_yol = hedef.join(&ad);
        if tur.is_dir() {
            // udf-tmp açık UDF'lerin geçici dosyalarıdır, taşınmaz.
            if ust_duzey && ad == "udf-tmp" {
                continue;
            }
            doldur(&yol, &hedef_yol, false, say)?;
        } else if tur.is_file() && !hedef_yol.exists() {
            let mut gecici = hedef_yol.clone().into_os_string();
            gecici.push(GECICI_SON);
            fs::copy(&yol, &gecici)?;
            fs::rename(&gecici, &hedef_yol)?;
            *say += 1;
        }
    }
    Ok(())
}

/// Eski klasördeki eksik dosyaları yeni klasöre ekler, yenileri ezmez; bitince işaret dosyasını yazar.
/// Hata olursa işaret yazılmaz, sonraki açılış kaldığı yerden dener. Eski klasöre dokunulmaz.
pub fn migrate_legacy(new_dir: &Path) -> io::Result<bool> {
    let Some(ust) = new_dir.parent() else { return Ok(false) };
    let eski = ust.join(ESKI_AD);
    if !eski.is_dir() || new_dir.join(ISARET).exists() {
        return Ok(false);
    }
    fs::create_dir_all(new_dir)?;
    artik_sil(new_dir)?;
    let mut say = 0;
    doldur(&eski, new_dir, true, &mut say)?;
    fs::write(new_dir.join(ISARET), b"")?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    // (kök, eski, yeni): eski klasör bir kardeş, yeni klasör henüz yok.
    fn kur(ad: &str) -> (PathBuf, PathBuf, PathBuf) {
        let kok = crate::testtmp::dir(&format!("legacy-{ad}"));
        let eski = kok.join(ESKI_AD);
        fs::create_dir_all(&eski).unwrap();
        (kok.clone(), eski, kok.join("dev.mdogan.yadatas"))
    }

    fn eski_doldur(eski: &Path) {
        fs::create_dir_all(eski.join("recovery")).unwrap();
        fs::write(eski.join("settings.json"), b"{\"a\":1}").unwrap();
        fs::write(eski.join("history.json"), b"[1,2]").unwrap();
        fs::write(eski.join("recovery/a.json"), b"rec").unwrap();
    }

    #[test]
    fn copies_when_only_old_exists() {
        let (_k, eski, yeni) = kur("copies");
        eski_doldur(&eski);
        assert!(migrate_legacy(&yeni).unwrap());
        assert_eq!(fs::read(yeni.join("settings.json")).unwrap(), b"{\"a\":1}");
        assert_eq!(fs::read(yeni.join("history.json")).unwrap(), b"[1,2]");
        assert_eq!(fs::read(yeni.join("recovery/a.json")).unwrap(), b"rec");
        assert!(yeni.join(ISARET).exists());
        assert!(eski.join("settings.json").exists());
        assert!(!eski.join(ISARET).exists());
    }

    #[test]
    fn skips_udf_tmp() {
        let (_k, eski, yeni) = kur("udf");
        eski_doldur(&eski);
        fs::create_dir_all(eski.join("udf-tmp")).unwrap();
        fs::write(eski.join("udf-tmp/x.pdf"), b"x").unwrap();
        assert!(migrate_legacy(&yeni).unwrap());
        assert!(!yeni.join("udf-tmp").exists());
    }

    #[test]
    fn existing_new_files_not_overwritten_but_missing_filled() {
        let (_k, eski, yeni) = kur("fill");
        fs::write(eski.join("settings.json"), "eski").unwrap();
        fs::write(eski.join("history.json"), "gecmis").unwrap();
        fs::create_dir_all(&yeni).unwrap();
        fs::write(yeni.join("settings.json"), "yeni").unwrap();
        assert!(migrate_legacy(&yeni).unwrap());
        assert_eq!(fs::read(yeni.join("settings.json")).unwrap(), b"yeni");
        assert_eq!(fs::read(yeni.join("history.json")).unwrap(), b"gecmis");
        assert!(yeni.join(ISARET).exists());
    }

    #[test]
    fn marker_present_is_noop() {
        let (_k, eski, yeni) = kur("marker");
        eski_doldur(&eski);
        fs::create_dir_all(&yeni).unwrap();
        fs::write(yeni.join(ISARET), b"").unwrap();
        assert!(!migrate_legacy(&yeni).unwrap());
        assert!(!yeni.join("settings.json").exists());
    }

    #[test]
    fn no_old_dir_is_noop() {
        let (_k, eski, yeni) = kur("noold");
        fs::remove_dir_all(&eski).unwrap();
        assert!(!migrate_legacy(&yeni).unwrap());
        assert!(!yeni.exists());
    }

    #[test]
    fn retry_after_partial() {
        let (_k, eski, yeni) = kur("retry");
        eski_doldur(&eski);
        fs::create_dir_all(&yeni).unwrap();
        fs::write(yeni.join("x.json.tasima-tmp"), "yarim").unwrap();
        fs::write(yeni.join("settings.json.tasima-tmp"), "yarim").unwrap();
        assert!(migrate_legacy(&yeni).unwrap());
        assert!(!yeni.join("x.json.tasima-tmp").exists());
        assert!(!yeni.join("settings.json.tasima-tmp").exists());
        assert_eq!(fs::read(yeni.join("settings.json")).unwrap(), b"{\"a\":1}");
        assert!(yeni.join("recovery/a.json").exists());
        assert!(yeni.join(ISARET).exists());
    }
}
