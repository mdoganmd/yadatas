fn cargo_tree(extra: &[&str]) -> String {
    // Cargo.lock hedeften bağımsızdır; tauri, reqwest'i yalnızca mobil hedefler için listeler. Windows'a giden ağaç denetlenir.
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
    let out = std::process::Command::new(env!("CARGO"))
        .args(["tree", "--target", "x86_64-pc-windows-msvc", "-e", "normal,build", "--frozen"])
        .args(extra)
        .current_dir(root)
        .output()
        .unwrap();
    assert!(out.status.success(), "cargo tree başarısız: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn no_network_dependencies() {
    let tree = cargo_tree(&["-p", "app", "--prefix", "none"]);
    for banned in ["tauri-plugin-http", "ureq"] {
        assert!(!tree.lines().any(|l| l.starts_with(&format!("{banned} v"))), "{banned} bağımlılığı var");
    }
    // reqwest yalnız güncelleme eklentisinin altından gelir.
    let users = cargo_tree(&["-i", "reqwest", "--prefix", "depth", "--depth", "1"]);
    let direct: Vec<&str> = users.lines().filter_map(|l| l.strip_prefix('1')).map(|l| l.split(' ').next().unwrap()).collect();
    assert_eq!(direct, ["tauri-plugin-updater"]);
}

fn config() -> serde_json::Value {
    serde_json::from_str(&std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tauri.conf.json")).unwrap()).unwrap()
}

#[test]
fn updater_has_one_address_and_safe_settings() {
    let updater = &config()["plugins"]["updater"];
    assert_eq!(updater["endpoints"], serde_json::json!(["https://github.com/mdoganmd/yadatas/releases/latest/download/latest.json"]));
    assert_eq!(updater["requireSignedVersion"], true);
    assert_eq!(updater["allowDowngrades"], false);
    assert!(!updater.to_string().contains("dangerous"));
    assert_eq!(updater["windows"], serde_json::json!({ "installMode": "passive", "installerArgs": ["/R"] }));
    // Eklentinin kurucuyu eski komut satırıyla açması kurulum yapmadan sınanamıyor: kaynak satırı denetlenir.
    let source = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/update.rs")).unwrap();
    assert!(source.contains(".restart_after_install(false)"));
}

#[test]
fn frontend_has_no_updater_permission() {
    // tauri.conf.json içine gömülü yetki de olamaz.
    assert!(!config()["app"].to_string().contains("updater:"));
    for entry in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/capabilities")).unwrap() {
        let text = std::fs::read_to_string(entry.unwrap().path()).unwrap();
        assert!(!text.contains("updater:"));
    }
}

#[test]
fn csp_is_exactly_the_local_only_policy() {
    let conf = config();
    assert_eq!(conf["app"]["security"]["csp"], "default-src 'self'; img-src 'self' data: blob:; style-src 'self' 'unsafe-inline'; connect-src ipc: http://ipc.localhost");
}
