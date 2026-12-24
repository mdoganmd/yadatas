//! Sahte sunucu yalnız 127.0.0.1'de; deneme anahtarı test sırasında üretilir ve silinir.
use super::*;
use crate::testtmp::dir;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::Command;
use std::sync::{Arc, OnceLock};
use std::time::Instant;
use tauri::test::{mock_builder, mock_context, noop_assets, MockRuntime};
use tauri::Listener;

const PAYLOAD: &[u8] = b"MZ deneme kurucusu";

struct Keys {
    public: String,
    /// `PAYLOAD` için, 1.2.0'a bağlı.
    signature: String,
    /// Aynı anahtar, başka baytlar.
    other: String,
}

fn keys() -> &'static Keys {
    static KEYS: OnceLock<Keys> = OnceLock::new();
    KEYS.get_or_init(|| {
        let tmp = std::env::temp_dir().join(format!("app-update-anahtar-{}", std::process::id()));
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
        tauri(&["generate", "--ci", "-p", "x", "-w", "key"]);
        let sign = |name: &str, bytes: &[u8]| {
            std::fs::write(tmp.join(name), bytes).unwrap();
            tauri(&["sign", "-f", "key", "-p", "x", "--app-version", "1.2.0", name]);
            std::fs::read_to_string(tmp.join(format!("{name}.sig"))).unwrap().trim().to_owned()
        };
        let keys = Keys {
            signature: sign("a-setup.exe", PAYLOAD),
            other: sign("b-setup.exe", b"MZ baska"),
            public: std::fs::read_to_string(tmp.join("key.pub")).unwrap().trim().to_owned(),
        };
        std::fs::remove_dir_all(&tmp).unwrap();
        keys
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Body {
    Good,
    Truncated,
    Endless,
    Huge,
    Stalled,
}

struct Server {
    base: String,
    /// Gelen isteklerin başlıkları (istek satırı dahil).
    requests: Arc<Mutex<Vec<String>>>,
    /// İstemci, askıdaki indirmenin bağlantısını kapattı.
    dropped: Arc<AtomicBool>,
}

impl Server {
    fn count(&self, path: &str) -> usize {
        self.requests.lock().unwrap().iter().filter(|r| r.starts_with(&format!("GET {path}"))).count()
    }
}

/// `manifest` = None: istek yanıtsız bırakılır.
fn server(manifest: impl Fn(&str) -> Option<String> + Send + Sync + 'static, body: Body) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = Server { base: base.clone(), requests: Default::default(), dropped: Default::default() };
    let (requests, dropped, manifest) = (server.requests.clone(), server.dropped.clone(), Arc::new(manifest));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let (stream, base, requests, dropped, manifest) = (stream.unwrap(), base.clone(), requests.clone(), dropped.clone(), manifest.clone());
            std::thread::spawn(move || answer(stream, &base, &requests, &dropped, &*manifest, body));
        }
    });
    server
}

fn answer(mut stream: TcpStream, base: &str, requests: &Mutex<Vec<String>>, dropped: &AtomicBool, manifest: &dyn Fn(&str) -> Option<String>, body: Body) {
    let mut head = Vec::new();
    let mut byte = [0u8];
    while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).is_ok_and(|n| n == 1) {
        head.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    requests.lock().unwrap().push(head.clone());
    // İstemci bağlantıyı kapatana dek bekler.
    let hang = |mut stream: TcpStream| {
        let _ = stream.read(&mut [0u8]);
        dropped.store(true, Ordering::SeqCst);
    };
    let ok = |length: usize| format!("HTTP/1.1 200 OK\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n");
    if head.starts_with("GET /latest.json") {
        match manifest(base) {
            Some(json) => {
                let _ = write!(stream, "{}{json}", ok(json.len()));
            }
            None => hang(stream),
        }
        return;
    }
    match body {
        Body::Good => {
            let _ = stream.write_all(ok(PAYLOAD.len()).as_bytes());
            // İki pencereli testte indirme bir süre sürsün.
            std::thread::sleep(Duration::from_millis(100));
            let _ = stream.write_all(PAYLOAD);
        }
        Body::Truncated => {
            let _ = stream.write_all(ok(PAYLOAD.len() + 100).as_bytes());
            let _ = stream.write_all(PAYLOAD);
        }
        Body::Huge => {
            let _ = stream.write_all(ok(1 << 30).as_bytes());
            let _ = stream.write_all(PAYLOAD);
            hang(stream);
        }
        Body::Endless => {
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n");
            while stream.write_all(&[0u8; 4096]).is_ok() {}
        }
        Body::Stalled => {
            // Bildirilen boy küçükken yarım gövde bu bilgisayarda istemciye hiç ulaşmadı; büyük boyla ulaşıyor.
            let _ = stream.write_all(ok(1 << 20).as_bytes());
            let _ = stream.write_all(PAYLOAD);
            hang(stream);
        }
    }
}

fn manifest(version: &'static str, signature: fn() -> String) -> impl Fn(&str) -> Option<String> {
    move |base| {
        Some(serde_json::json!({ "version": version, "platforms": { "windows-x86_64": { "url": format!("{base}/dl/kur.exe"), "signature": signature() } } }).to_string())
    }
}

fn good() -> String {
    keys().signature.clone()
}

/// Kurulu sürüm sahte uygulamada 0.1.0'dır. Ayarlar gerçek `tauri.conf.json`'dan; adres ve anahtar denemeden.
fn app(server: &Server, tune: impl FnOnce(&mut Updates)) -> tauri::App<MockRuntime> {
    let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
    let mut context = mock_context(noop_assets());
    context.config_mut().plugins.0.insert("updater".into(), conf["plugins"]["updater"].clone());
    let app = mock_builder().plugin(tauri_plugin_updater::Builder::new().build()).build(context).unwrap();
    let store = Store::load(dir("update-app"));
    let source = Source::Test(TestSource {
        endpoint: format!("{}/latest.json", server.base),
        pubkey: keys().public.clone(),
        download_root: format!("{}/dl/", server.base),
        marker: None,
        fail_install: false,
    });
    let mut updates = Updates::start(&store, "0.1.0", false, source);
    tune(&mut updates);
    app.manage(store);
    app.manage(updates);
    app.manage(crate::windows::Windows::default());
    app
}

fn run_check(app: &tauri::App<MockRuntime>) -> CheckResult {
    tauri::async_runtime::block_on(check(app.handle()))
}

fn state(app: &tauri::App<MockRuntime>) -> UpdateState {
    app.state::<Updates>().lock().state.clone()
}

#[track_caller]
fn wait(mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(20), "zaman aşımı");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn finished(app: &tauri::App<MockRuntime>) -> UpdateState {
    wait(|| !matches!(state(app), UpdateState::Downloading { .. }));
    state(app)
}

fn available(version: &str) -> CheckResult {
    CheckResult::Available { version: version.into() }
}

#[test]
fn versions_are_three_numbers_and_short() {
    assert_eq!(version("1.2.3"), Some((1, 2, 3)));
    assert_eq!(version("10.0.0"), Some((10, 0, 0)));
    for bad in ["", "1.2", "1.2.3.4", "1..3", "v1.2.3", "1.2.3-beta", "+1.2.3", "1.2.3/..", "1.2.0000000000000000000000000000000"] {
        assert_eq!(version(bad), None, "{bad}");
    }
    assert!(newer("1.10.0", "1.9.9") && !newer("1.0.0", "1.0.0") && !newer("x", "1.0.0"));
}

#[test]
fn due_after_a_day_or_when_the_clock_went_back() {
    let now = 10 * DAY_MS;
    for consent in [None, Some(false)] {
        assert!(!due(consent, None, now));
    }
    assert!(due(Some(true), None, now));
    assert!(!due(Some(true), Some(now), now));
    assert!(!due(Some(true), Some(now - DAY_MS + 1), now));
    assert!(due(Some(true), Some(now - DAY_MS), now));
    assert!(due(Some(true), Some(now + 1), now));
}

#[test]
fn notes_only_after_an_update() {
    assert!(!show_notes(false, None, "1.1.0"));
    assert!(!show_notes(false, Some("1.0.0"), "1.1.0"));
    assert!(show_notes(true, None, "1.1.0"));
    assert!(show_notes(true, Some("1.0.9"), "1.1.0"));
    assert!(!show_notes(true, Some("1.1.0"), "1.1.0"));
    assert!(!show_notes(true, Some("1.2.0"), "1.1.0"));
}

#[test]
fn download_is_allowed_only_from_our_releases() {
    assert!(allowed_download("https://github.com/mdoganmd/yadatas/releases/download/v1.1.0/a-setup.exe"));
    for bad in [
        "http://github.com/mdoganmd/yadatas/releases/download/v1.1.0/a.exe",
        "https://github.com/mdoganmd/yadatas-x/releases/download/v1.1.0/a.exe",
        "https://github.com.kotu.example/mdoganmd/yadatas/releases/download/v1.1.0/a.exe",
        "https://github.com/mdoganmd/yadatas/releases/latest/download/a.exe",
        "https://github.com/mdoganmd/yadatas/releases/download/a.exe",
    ] {
        assert!(!allowed_download(bad), "{bad}");
    }
}

#[test]
fn debug_build_without_test_file_is_off() {
    assert!(matches!(Source::debug(None), Source::Off));
    let d = dir("update-source");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("bozuk.json"), "{").unwrap();
    assert!(matches!(Source::debug(Some(&d.join("bozuk.json"))), Source::Off));
    std::fs::write(d.join("tam.json"), r#"{"endpoint":"http://127.0.0.1:1/x","pubkey":"a","downloadRoot":"http://127.0.0.1:1/"}"#).unwrap();
    assert!(matches!(Source::debug(Some(&d.join("tam.json"))), Source::Test(_)));
}

#[test]
fn startup_notes_and_found_version() {
    // Taze kurulum: ilk açılışta da ikincisinde de not yok.
    let fresh = dir("update-fresh");
    let first = Updates::start(&Store::load(fresh.clone()), "1.1.0", false, Source::Off);
    assert_eq!(first.lock().notes, None);
    let second = Updates::start(&Store::load(fresh), "1.1.0", true, Source::Off);
    assert_eq!(second.lock().notes, None);
    // Ayarını hiç değiştirmemiş 1.0.5 kullanıcısı: not var, gösterilene dek sürüm yazılmaz.
    let old = dir("update-105");
    let store = Store::load(old);
    let updates = Updates::start(&store, "1.1.0", true, Source::Off);
    assert_eq!(updates.lock().notes.as_deref(), Some("1.1.0"));
    assert_eq!(store.settings().last_run_version, None);
    // Bulunan sürüm düğmeyi geri getirir; uygulama o sürüme gelince silinir.
    store.record(|s| s.update_found = Some("1.2.0".into())).unwrap();
    assert_eq!(Updates::start(&store, "1.1.0", true, Source::Off).lock().state, UpdateState::Available { version: "1.2.0".into() });
    assert_eq!(Updates::start(&store, "1.2.0", true, Source::Off).lock().state, UpdateState::Idle);
    assert_eq!(store.settings().update_found, None);
}

#[test]
fn no_connection_without_consent() {
    let server = server(manifest("1.2.0", good), Body::Good);
    let app = app(&server, |_| {});
    for consent in [None, Some(false)] {
        app.state::<Store>().set_settings(crate::store::Settings { update_consent: consent, ..Default::default() }).unwrap();
        tauri::async_runtime::block_on(auto_check(app.handle()));
    }
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(server.requests.lock().unwrap().len(), 0);
    app.state::<Store>().record(|s| s.update_consent = Some(true)).unwrap();
    tauri::async_runtime::block_on(auto_check(app.handle()));
    // 24 saat dolmadan ikinci kez sorulmaz.
    tauri::async_runtime::block_on(auto_check(app.handle()));
    assert_eq!(server.count("/latest.json"), 1);
    assert_eq!(state(&app), UpdateState::Available { version: "1.2.0".into() });
}

#[test]
fn new_version_is_reported_and_the_request_carries_nothing_extra() {
    let server = server(manifest("1.2.0", good), Body::Good);
    let app = app(&server, |_| {});
    assert_eq!(run_check(&app), available("1.2.0"));
    let settings = app.state::<Store>().settings();
    assert_eq!(settings.update_found.as_deref(), Some("1.2.0"));
    assert!(settings.update_last_check.is_some());
    let request = server.requests.lock().unwrap()[0].clone();
    let mut lines = request.lines();
    assert_eq!(lines.next(), Some("GET /latest.json HTTP/1.1"));
    for line in lines.filter(|l| !l.is_empty()) {
        let name = line.split(':').next().unwrap().to_ascii_lowercase();
        assert!(["host", "accept", "user-agent"].contains(&name.as_str()), "{line}");
    }
}

#[test]
fn same_and_older_versions_are_current() {
    for version in ["0.1.0", "0.0.9"] {
        let server = server(manifest(version, good), Body::Good);
        let app = app(&server, |_| {});
        app.state::<Store>().record(|s| s.update_found = Some("1.2.0".into())).unwrap();
        assert_eq!(run_check(&app), CheckResult::Current);
        assert_eq!(state(&app), UpdateState::Idle);
        assert_eq!(app.state::<Store>().settings().update_found, None);
    }
}

#[test]
fn silent_or_broken_server_is_unreachable_and_not_recorded() {
    let silent = server(|_| None, Body::Good);
    let broken = server(|_| Some("{bozuk".into()), Body::Good);
    let odd = server(manifest("1.2.0-beta", good), Body::Good);
    for server in [silent, broken, odd] {
        let app = app(&server, |u| u.limits.check = Duration::from_secs(1));
        assert_eq!(run_check(&app), CheckResult::Unreachable);
        assert_eq!(state(&app), UpdateState::Idle);
        assert_eq!(app.state::<Store>().settings().update_last_check, None);
    }
}

#[test]
fn download_verifies_once_and_is_not_repeated() {
    let server = server(manifest("1.2.0", good), Body::Good);
    let app = app(&server, |_| {});
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    app.listen_any("update-state", move |e| log.lock().unwrap().push(e.payload().to_owned()));
    run_check(&app);
    // İki pencereden aynı anda "Güncelle".
    download(app.handle(), "main");
    download(app.handle(), "main");
    assert_eq!(finished(&app), UpdateState::Ready { version: "1.2.0".into() });
    download(app.handle(), "main");
    cancel(app.handle());
    assert_eq!(run_check(&app), available("1.2.0"));
    assert_eq!(state(&app), UpdateState::Ready { version: "1.2.0".into() });
    assert_eq!(server.count("/dl/kur.exe"), 1);
    assert_eq!(app.state::<Updates>().lock().pending.as_ref().unwrap().1, PAYLOAD);
    let seen = seen.lock().unwrap().join("\n");
    assert_eq!(
        seen,
        [
            r#"{"state":"available","version":"1.2.0"}"#,
            r#"{"state":"downloading","version":"1.2.0","got":0,"total":null}"#,
            &format!(r#"{{"state":"downloading","version":"1.2.0","got":{n},"total":{n}}}"#, n = PAYLOAD.len()),
            r#"{"state":"ready","version":"1.2.0"}"#,
        ]
        .join("\n")
    );
}

/// Denetle, indir, sonucu döndür.
fn attempt(server: &Server, tune: impl FnOnce(&mut Updates)) -> (tauri::App<MockRuntime>, UpdateState) {
    let app = app(server, tune);
    run_check(&app);
    download(app.handle(), "main");
    let end = finished(&app);
    assert!(app.state::<Updates>().lock().pending.is_none());
    (app, end)
}

const VERIFY: UpdateState = UpdateState::Failed { kind: Failure::Verify };
const NETWORK: UpdateState = UpdateState::Failed { kind: Failure::Network };

#[test]
fn wrong_signature_version_or_key_is_refused() {
    let wrong_bytes = server(manifest("1.2.0", || keys().other.clone()), Body::Good);
    let garbage = server(manifest("1.2.0", || "bozuk imza".into()), Body::Good);
    let wrong_version = server(manifest("1.3.0", good), Body::Good);
    for server in [wrong_bytes, garbage, wrong_version] {
        assert_eq!(attempt(&server, |_| {}).1, VERIFY);
    }
    // Yayın yapılandırmasındaki anahtar boşken hiçbir imza geçmez.
    let server = server(manifest("1.2.0", good), Body::Good);
    let empty_key = |u: &mut Updates| {
        if let Source::Test(t) = &mut u.source {
            t.pubkey.clear();
        }
    };
    assert_eq!(attempt(&server, empty_key).1, VERIFY);
}

#[test]
fn address_outside_the_allowed_root_is_not_fetched() {
    let server = server(manifest("1.2.0", good), Body::Good);
    let narrow = |u: &mut Updates| {
        if let Source::Test(t) = &mut u.source {
            t.download_root.push_str("baska/");
        }
    };
    let (app, end) = attempt(&server, narrow);
    assert_eq!(end, VERIFY);
    assert_eq!(server.count("/dl/"), 0);
    // Pencerecik kapanınca hata silinir.
    cancel(app.handle());
    assert_eq!(state(&app), UpdateState::Idle);
}

#[test]
fn cut_endless_oversized_and_silent_downloads_fail() {
    assert_eq!(attempt(&server(manifest("1.2.0", good), Body::Truncated), |_| {}).1, NETWORK);
    assert_eq!(attempt(&server(manifest("1.2.0", good), Body::Endless), |u| u.limits.max = 64 * 1024).1, NETWORK);
    // Boyu baştan büyük bildirilen dosya, 30 sn beklenmeden bırakılır.
    let start = Instant::now();
    assert_eq!(attempt(&server(manifest("1.2.0", good), Body::Huge), |_| {}).1, NETWORK);
    assert!(start.elapsed() < Duration::from_secs(15));
    assert_eq!(attempt(&server(manifest("1.2.0", good), Body::Stalled), |u| u.limits.idle = Duration::from_secs(1)).1, NETWORK);
}

#[test]
fn cancel_stops_the_download_and_closes_the_connection() {
    let server = server(manifest("1.2.0", good), Body::Stalled);
    let app = app(&server, |_| {});
    run_check(&app);
    download(app.handle(), "main");
    wait(|| matches!(state(&app), UpdateState::Downloading { got, .. } if got > 0));
    cancel(app.handle());
    assert_eq!(state(&app), UpdateState::Available { version: "1.2.0".into() });
    wait(|| server.dropped.load(Ordering::SeqCst));
    assert_eq!(state(&app), UpdateState::Available { version: "1.2.0".into() });
    assert!(app.state::<Updates>().lock().pending.is_none());
}

#[test]
fn defaults_match_the_design() {
    let updates = Updates::start(&Store::load(dir("update-limits")), "1.1.0", false, Source::Off);
    assert_eq!((updates.limits.check.as_secs(), updates.limits.idle.as_secs(), updates.limits.max), (15, 30, 64 * 1024 * 1024));
}

/// İndirilmiş, kuruluma hazır uygulama.
fn ready(server: &Server, tune: impl FnOnce(&mut TestSource)) -> tauri::App<MockRuntime> {
    let app = app(server, |u| {
        if let Source::Test(t) = &mut u.source {
            tune(t);
        }
    });
    run_check(&app);
    download(app.handle(), "main");
    assert_eq!(finished(&app), UpdateState::Ready { version: "1.2.0".into() });
    app
}

#[test]
fn second_press_asks_the_window_to_close() {
    let server = server(manifest("1.2.0", good), Body::Good);
    let app = ready(&server, |_| {});
    let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default()).build().unwrap();
    let asked = Arc::new(AtomicBool::new(false));
    let seen = asked.clone();
    window.listen("update-close", move |_| seen.store(true, Ordering::SeqCst));
    assert!(app.state::<crate::windows::Windows>().lock().open("main"));
    download(app.handle(), "main");
    wait(|| asked.load(Ordering::SeqCst));
    assert!(app.state::<crate::windows::Windows>().install_pending());
    assert_eq!(server.count("/dl/kur.exe"), 1);
}

#[test]
fn install_writes_the_marker_instead_of_launching() {
    let server = server(manifest("1.2.0", good), Body::Good);
    let marker = dir("update-marker");
    std::fs::create_dir_all(&marker).unwrap();
    let file = marker.join("kuruldu");
    let target = file.clone();
    let app = ready(&server, move |t| t.marker = Some(target));
    assert_eq!(install(app.handle()), Ok(()));
    assert_eq!(std::fs::read_to_string(file).unwrap(), "1.2.0");
    assert!(app.state::<Updates>().lock().pending.is_none());
}

#[test]
fn failed_installer_is_reported_and_can_be_retried() {
    let server = server(manifest("1.2.0", good), Body::Good);
    let app = ready(&server, |t| t.fail_install = true);
    assert_eq!(install(app.handle()), Err(()));
    assert_eq!(state(&app), UpdateState::Failed { kind: Failure::Install });
    assert!(app.state::<Updates>().lock().pending.is_none());
    cancel(app.handle());
    assert_eq!(state(&app), UpdateState::Available { version: "1.2.0".into() });
    download(app.handle(), "main");
    assert_eq!(finished(&app), UpdateState::Ready { version: "1.2.0".into() });
}

#[test]
fn ready_package_is_dropped_when_the_server_no_longer_offers_it() {
    let offered = Arc::new(Mutex::new("1.2.0"));
    let current = offered.clone();
    let server = server(
        move |base| {
            let version: &'static str = *current.lock().unwrap();
            manifest(version, good)(base)
        },
        Body::Good,
    );
    let app = ready(&server, |_| {});
    // Kurulum beklerken dokunulmaz.
    let windows = app.state::<Windows>();
    windows.lock().open("main");
    windows.lock().begin_install("main");
    *offered.lock().unwrap() = "1.3.0";
    run_check(&app);
    assert_eq!(state(&app), UpdateState::Ready { version: "1.2.0".into() });
    // Yeni pencere beklemeyi düşürür; sonraki denetim yeni durumu alır.
    windows.next_label();
    run_check(&app);
    assert_eq!(state(&app), UpdateState::Available { version: "1.3.0".into() });
    assert!(app.state::<Updates>().lock().pending.is_none());
}

#[test]
fn busy_window_is_reported_to_the_button() {
    let server = server(manifest("1.2.0", good), Body::Good);
    let app = ready(&server, |_| {});
    let windows = app.state::<Windows>();
    windows.lock().open("main");
    windows.lock().set_busy("main", true);
    let answer = |started: Started| serde_json::to_string(&started).unwrap();
    assert_eq!(answer(download(app.handle(), "main")), r#"{"started":false,"reason":"busy"}"#);
    assert!(!windows.install_pending());
    windows.lock().set_busy("main", false);
    assert_eq!(answer(download(app.handle(), "main")), r#"{"started":true}"#);
    assert!(windows.install_pending());
}

#[test]
fn a_window_still_opening_is_reported_to_the_button() {
    let server = server(manifest("1.2.0", good), Body::Good);
    let app = ready(&server, |_| {});
    let windows = app.state::<Windows>();
    windows.lock().open("main");
    let opening = windows.next_label();
    let answer = serde_json::to_string(&download(app.handle(), "main")).unwrap();
    assert_eq!(answer, r#"{"started":false,"reason":"opening"}"#);
    assert!(!windows.install_pending());
    windows.lock().open(&opening);
    assert_eq!(download(app.handle(), "main"), STARTED);
    assert!(windows.install_pending());
}

#[test]
fn closing_a_failure_returns_to_the_found_version_unless_unverified() {
    let server = server(manifest("1.2.0", good), Body::Truncated);
    let (app, end) = attempt(&server, |_| {});
    assert_eq!(end, NETWORK);
    cancel(app.handle());
    assert_eq!(state(&app), UpdateState::Available { version: "1.2.0".into() });
}

#[test]
fn a_late_result_of_a_cancelled_download_is_discarded() {
    let server = server(manifest("1.2.0", good), Body::Good);
    let app = app(&server, |_| {});
    run_check(&app);
    download(app.handle(), "main");
    // Durdurma yetişemezse sonuç yine gelir: yalnız iş numarası değiştirilip görev sonuna kadar beklenir.
    let task = {
        let updates = app.state::<Updates>();
        let mut inner = updates.lock();
        inner.job += 1;
        inner.task.take().unwrap()
    };
    tauri::async_runtime::block_on(task).unwrap();
    assert!(app.state::<Updates>().lock().pending.is_none());
    assert!(matches!(state(&app), UpdateState::Downloading { .. }));
}

#[test]
fn window_bound_commands_keep_their_one_line_rules() {
    // İki komut gerçek pencere türüne bağlı, sahte uygulamada çağrılamıyor: kaynak satırı denetlenir.
    assert!(include_str!("windows.rs").contains("lock().is_asked(window.label(), id)"));
    assert!(include_str!("update.rs").contains("store.record(|s| s.last_run_version = Some(current));"));
}
