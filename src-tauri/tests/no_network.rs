#[test]
fn no_network_dependencies() {
    // Cargo.lock hedeften bağımsızdır; tauri, reqwest'i yalnızca mobil hedefler için listeler. Windows'a giden ağaç denetlenir.
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
    let out = std::process::Command::new(env!("CARGO"))
        .args(["tree", "-p", "app", "--target", "x86_64-pc-windows-msvc", "-e", "normal,build", "--prefix", "none", "--frozen"])
        .current_dir(root)
        .output()
        .unwrap();
    assert!(out.status.success(), "cargo tree başarısız: {}", String::from_utf8_lossy(&out.stderr));
    let tree = String::from_utf8(out.stdout).unwrap();
    for banned in ["tauri-plugin-http", "tauri-plugin-updater", "reqwest", "ureq"] {
        assert!(!tree.lines().any(|l| l.starts_with(&format!("{banned} v"))), "{banned} bağımlılığı var");
    }
}

#[test]
fn csp_is_exactly_the_local_only_policy() {
    let conf: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tauri.conf.json")).unwrap()).unwrap();
    assert_eq!(conf["app"]["security"]["csp"], "default-src 'self'; img-src 'self' data: blob:; style-src 'self' 'unsafe-inline'; connect-src ipc: http://ipc.localhost");
}
