//! Yayından önce: kurulum dosyasının imzası `tauri.conf.json`'daki açık anahtarla doğrulanır.
//! `cargo run -p app --example surum-dogrula -- <kurulum> <kurulum.sig> <x.y.z>`
use minisign_verify::{PublicKey, Signature};
use std::process::ExitCode;

/// Açık anahtar ve `.sig` dosyaları, minisign metninin Base64'üdür.
fn base64_text(encoded: &str) -> Option<String> {
    let mut out = Vec::new();
    let (mut bits, mut count) = (0u32, 0u32);
    for byte in encoded.trim().trim_end_matches('=').bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = (bits << 6) | u32::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    String::from_utf8(out).ok()
}

/// İmza dosyanın üstünde geçerli olmalı ve imzalı açıklama tam bu sürümü söylemeli.
fn verify(pubkey: &str, installer: &str, signature: &str, version: &str) -> Result<(), String> {
    let key = base64_text(pubkey)
        .and_then(|text| PublicKey::decode(&text).ok())
        .ok_or("Açık anahtar boş ya da geçersiz (tauri.conf.json, plugins.updater.pubkey).")?;
    let text = std::fs::read_to_string(signature).map_err(|e| format!("İmza dosyası okunamadı: {signature} ({e})"))?;
    let sig = base64_text(&text)
        .and_then(|text| Signature::decode(&text).ok())
        .ok_or_else(|| format!("İmza dosyası bozuk: {signature}"))?;
    let bytes = std::fs::read(installer).map_err(|e| format!("Kurulum dosyası okunamadı: {installer} ({e})"))?;
    key.verify(&bytes, &sig, true).map_err(|_| "İmza bu dosyaya ya da bu anahtara uymuyor.".to_owned())?;
    // Açıklama ancak imza doğrulandıktan sonra güvenilirdir.
    let signed = sig.trusted_comment().split('\t').find_map(|field| field.strip_prefix("version:"));
    if signed != Some(version) {
        return Err(format!("İmza {version} sürümüne bağlı değil (imzadaki: {}).", signed.unwrap_or("yok")));
    }
    Ok(())
}

fn configured_pubkey() -> Result<String, String> {
    let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tauri.conf.json"))
        .map_err(|e| format!("tauri.conf.json okunamadı ({e})"))?;
    let config: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("tauri.conf.json bozuk ({e})"))?;
    Ok(config["plugins"]["updater"]["pubkey"].as_str().unwrap_or_default().to_owned())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.as_slice() {
        [installer, signature, version] => configured_pubkey().and_then(|key| verify(&key, installer, signature, version)),
        _ => Err("Kullanım: surum-dogrula <kurulum> <kurulum.sig> <x.y.z>".to_owned()),
    };
    match result {
        Ok(()) => {
            println!("İmza doğrulandı.");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    /// Deneme anahtarı test sırasında üretilir ve klasörüyle silinir.
    #[test]
    fn accepts_only_the_signed_file_version_and_key() {
        let tmp = std::env::temp_dir().join(format!("app-surum-dogrula-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let tauri = |args: &[&str]| {
            let mut command = Command::new("node");
            command.arg(concat!(env!("CARGO_MANIFEST_DIR"), "/../node_modules/@tauri-apps/cli/tauri.js")).arg("signer").args(args).current_dir(&tmp);
            // Ortamda gerçek anahtar tanımlıysa bile kullanılmaz.
            for name in ["TAURI_SIGNING_PRIVATE_KEY", "TAURI_SIGNING_PRIVATE_KEY_PATH", "TAURI_SIGNING_PRIVATE_KEY_PASSWORD"] {
                command.env_remove(name);
            }
            let out = command.output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        };
        let path = |name: &str| tmp.join(name).to_string_lossy().into_owned();
        std::fs::write(path("kur.exe"), b"MZ deneme").unwrap();
        std::fs::write(path("baska.exe"), b"MZ baska").unwrap();
        for key in ["key", "other"] {
            tauri(&["generate", "--ci", "-p", "x", "-w", key]);
        }
        tauri(&["sign", "-f", "key", "-p", "x", "--app-version", "1.2.0", "kur.exe"]);
        let read = |name: &str| std::fs::read_to_string(path(name)).unwrap();
        let (key, other, sig) = (read("key.pub"), read("other.pub"), path("kur.exe.sig"));
        std::fs::write(path("bozuk.sig"), "bozuk").unwrap();

        assert_eq!(verify(&key, &path("kur.exe"), &sig, "1.2.0"), Ok(()));
        let failures = [
            (verify("", &path("kur.exe"), &sig, "1.2.0"), "Açık anahtar"),
            (verify("YWJj", &path("kur.exe"), &sig, "1.2.0"), "Açık anahtar"),
            (verify(&other, &path("kur.exe"), &sig, "1.2.0"), "uymuyor"),
            (verify(&key, &path("baska.exe"), &sig, "1.2.0"), "uymuyor"),
            (verify(&key, &path("kur.exe"), &path("bozuk.sig"), "1.2.0"), "bozuk"),
            (verify(&key, &path("kur.exe"), &sig, "1.3.0"), "bağlı değil"),
            (verify(&key, &path("kur.exe"), &sig, "1.2"), "bağlı değil"),
            (verify(&key, &path("yok.exe"), &sig, "1.2.0"), "okunamadı"),
            (verify(&key, &path("kur.exe"), &path("yok.sig"), "1.2.0"), "okunamadı"),
        ];
        std::fs::remove_dir_all(&tmp).unwrap();
        for (result, expected) in failures {
            assert!(result.as_ref().is_err_and(|m| m.contains(expected)), "{expected}: {result:?}");
        }
    }
}
