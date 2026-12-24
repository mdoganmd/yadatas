//! Güncelleme denetimi ve indirme. Uygulamada ağa bağlanan tek dosya budur.
use crate::dto::ErrorDto;
use crate::recovery::now_ms;
use crate::store::Store;
use crate::windows::{Start, Windows};
use serde::Serialize;
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::task::Poll;
use std::time::Duration;
use tauri::async_runtime::JoinHandle;
use tauri::{AppHandle, Emitter, Manager, Runtime, State};
use tauri_plugin_updater::{Error, Update, UpdaterExt};

const DAY_MS: u64 = 24 * 60 * 60 * 1000;
const STARTUP_DELAY: Duration = Duration::from_secs(5);
/// İlerleme olayı her parçada değil, bu kadar bayt biriktikçe gider.
const PROGRESS_STEP: u64 = 256 * 1024;
const RELEASES: &str = "https://github.com/mdoganmd/yadatas/releases";

/// `x.y.z` biçiminde, en çok 32 karakterlik sürüm numarası.
pub(crate) fn version(s: &str) -> Option<(u64, u64, u64)> {
    if s.len() > 32 {
        return None;
    }
    let mut parts = s.split('.').map(|n| n.bytes().all(|b| b.is_ascii_digit()).then(|| n.parse().ok()).flatten());
    let v = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(v)
}

fn newer(a: &str, b: &str) -> bool {
    matches!((version(a), version(b)), (Some(a), Some(b)) if a > b)
}

/// İzin "evet" ve son denetimden 24 saat geçmiş; gelecekteki tarih de "zamanı geldi" sayılır.
fn due(consent: Option<bool>, last: Option<u64>, now: u64) -> bool {
    consent == Some(true) && last.is_none_or(|last| now < last || now - last >= DAY_MS)
}

/// Kayıt yoksa (1.0.5 ve öncesi) ya da küçükse notlar gösterilir; ilk kurulumda gösterilmez.
fn show_notes(had_data: bool, last_run: Option<&str>, current: &str) -> bool {
    had_data && last_run.is_none_or(|last| version(last).is_none() || newer(current, last))
}

/// Adres `Url` olarak ayrıştırılmış olmalı (`..` parçaları çözülmüş).
fn allowed_download(url: &str) -> bool {
    url.strip_prefix(RELEASES).is_some_and(|rest| rest.starts_with("/download/v"))
}

/// Nereye bağlanılacağı. Deneme derlemesi `--update-test` olmadan hiç bağlanmaz.
pub(crate) enum Source {
    /// Adres ve açık anahtar `tauri.conf.json`'dan.
    #[cfg_attr(debug_assertions, allow(dead_code))]
    Release,
    #[cfg(debug_assertions)]
    Off,
    #[cfg(debug_assertions)]
    Test(TestSource),
}

#[cfg(debug_assertions)]
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TestSource {
    endpoint: String,
    pubkey: String,
    download_root: String,
    /// Kurucu yerine bu dosyaya sürüm yazılır.
    #[serde(default)]
    marker: Option<std::path::PathBuf>,
    /// Kurucu başlatılamamış gibi davranır.
    #[serde(default)]
    fail_install: bool,
}

impl Source {
    #[cfg(debug_assertions)]
    pub(crate) fn debug(path: Option<&std::path::Path>) -> Self {
        path.and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .map_or(Source::Off, Source::Test)
    }

    fn allows(&self, url: &str) -> bool {
        match self {
            Source::Release => allowed_download(url),
            #[cfg(debug_assertions)]
            Source::Off => false,
            #[cfg(debug_assertions)]
            Source::Test(t) => url.starts_with(&t.download_root),
        }
    }
}

struct Limits {
    check: Duration,
    /// Bu süre veri gelmezse indirme durur.
    idle: Duration,
    max: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "lowercase")]
pub(crate) enum UpdateState {
    Idle,
    Available { version: String },
    Downloading { version: String, got: u64, total: Option<u64> },
    Ready { version: String },
    Failed { kind: Failure },
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Failure {
    Network,
    /// İmza, imzadaki sürüm ya da indirme adresi uymadı: indirme sayfası bağlantısı gösterilmez.
    Verify,
    /// Kurucu başlatılamadı.
    Install,
}

#[derive(Debug, PartialEq, Serialize)]
pub(crate) struct Started {
    started: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<&'static str>,
}

const STARTED: Started = Started { started: true, reason: None };

#[derive(Debug, PartialEq, Serialize)]
#[serde(tag = "result", rename_all = "lowercase")]
pub(crate) enum CheckResult {
    Current,
    Available { version: String },
    Unreachable,
}

struct Inner {
    state: UpdateState,
    /// Vazgeçilen indirmenin geç gelen sonucu bu sayıyla elenir.
    job: u64,
    task: Option<JoinHandle<()>>,
    /// İmzası doğrulanmış kurucu; yalnız bellekte.
    pending: Option<(Update, Vec<u8>)>,
    /// Gösterilecek notların sürümü; ilk soran pencere alır.
    notes: Option<String>,
    loaded: bool,
    checking: bool,
}

pub(crate) struct Updates {
    source: Source,
    limits: Limits,
    inner: Mutex<Inner>,
}

impl Updates {
    /// Açılışta bir kez, ağa bağlanmadan.
    pub(crate) fn start(store: &Store, current: &str, had_data: bool, source: Source) -> Self {
        let settings = store.settings();
        let found = settings.update_found.filter(|v| newer(v, current));
        let notes = show_notes(had_data, settings.last_run_version.as_deref(), current).then(|| current.to_owned());
        let recorded = store.record(|s| {
            s.update_found = found.clone();
            if notes.is_none() {
                s.last_run_version = Some(current.to_owned());
            }
        });
        if let Err(e) = recorded {
            eprintln!("güncelleme ayarı yazılamadı: {:?}", e.kind());
        }
        let state = found.map_or(UpdateState::Idle, |version| UpdateState::Available { version });
        Updates {
            source,
            limits: Limits { check: Duration::from_secs(15), idle: Duration::from_secs(30), max: 64 * 1024 * 1024 },
            inner: Mutex::new(Inner { state, job: 0, task: None, pending: None, notes, loaded: false, checking: false }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Durum yalnız buradan değişir; her değişiklik bütün pencerelere gider.
fn set<R: Runtime>(app: &AppHandle<R>, inner: &mut Inner, state: UpdateState) {
    if inner.state != state {
        inner.state = state;
        let _ = app.emit("update-state", &inner.state);
    }
}

/// Sunucuya sorar. `Ok(None)` = güncel.
async fn fetch<R: Runtime>(app: &AppHandle<R>) -> Result<Option<Update>, ()> {
    let updates = app.state::<Updates>();
    let idle = updates.limits.idle;
    let builder = app
        .updater_builder()
        .timeout(updates.limits.check)
        // Açık kalan belge yeni sürüme komut satırıyla geri taşınmasın (`/R` yapılandırmadan gelir).
        .restart_after_install(false)
        .configure_client(move |c| c.read_timeout(idle).referer(false).https_only(!cfg!(debug_assertions)));
    let builder = match &updates.source {
        Source::Release => builder,
        #[cfg(debug_assertions)]
        Source::Off => return Err(()),
        #[cfg(debug_assertions)]
        Source::Test(t) => builder
            .no_proxy()
            .pubkey(&t.pubkey)
            .endpoints(vec![t.endpoint.parse().map_err(drop)?])
            .map_err(drop)?,
    };
    let found = builder.build().map_err(drop)?.check().await.map_err(drop)?;
    // Sürüm numarası arayüze ve bağlantıya gider: beklenen biçimde değilse yanıt geçersiz sayılır.
    if found.as_ref().is_some_and(|u| version(&u.version).is_none()) {
        return Err(());
    }
    Ok(found)
}

fn record_check<R: Runtime>(app: &AppHandle<R>, found: Option<&str>) {
    let now = now_ms();
    let _ = app.state::<Store>().record(|s| {
        s.update_last_check = Some(now);
        s.update_found = found.map(str::to_owned);
    });
}

async fn check<R: Runtime>(app: &AppHandle<R>) -> CheckResult {
    let Ok(found) = fetch(app).await else {
        return CheckResult::Unreachable;
    };
    let found = found.map(|u| u.version);
    record_check(app, found.as_deref());
    let updates = app.state::<Updates>();
    let mut inner = updates.lock();
    // Süren indirme bozulmaz. Hazır olan, sunucu artık onu önermiyorsa ve kurulum beklemiyorsa bırakılır.
    let keep = match &inner.state {
        UpdateState::Downloading { .. } => true,
        UpdateState::Ready { version } => found.as_ref() == Some(version) || app.state::<Windows>().install_pending(),
        _ => false,
    };
    if !keep {
        inner.pending = None;
        let state = found.clone().map_or(UpdateState::Idle, |version| UpdateState::Available { version });
        set(app, &mut inner, state);
    }
    found.map_or(CheckResult::Current, |version| CheckResult::Available { version })
}

/// Kendiliğinden denetim: yalnız izin varsa ve zamanı geldiyse.
pub(crate) async fn auto_check<R: Runtime>(app: &AppHandle<R>) {
    let settings = app.state::<Store>().settings();
    if !due(settings.update_consent, settings.update_last_check, now_ms()) {
        return;
    }
    let updates = app.state::<Updates>();
    if std::mem::replace(&mut updates.lock().checking, true) {
        return;
    }
    check(app).await;
    updates.lock().checking = false;
}

/// İlk pencere yüklenince 5 sn sonra bir kez.
pub(crate) fn page_loaded<R: Runtime>(app: &AppHandle<R>) {
    let Some(updates) = app.try_state::<Updates>() else { return };
    if std::mem::replace(&mut updates.lock().loaded, true) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(STARTUP_DELAY);
        tauri::async_runtime::block_on(auto_check(&app));
    });
}

fn failure(error: Error) -> Failure {
    match error {
        Error::Minisign(_) | Error::Base64(_) | Error::SignatureUtf8(_) | Error::MissingSignedVersion | Error::SignedVersionMismatch { .. } => Failure::Verify,
        _ => Failure::Network,
    }
}

async fn package<R: Runtime>(app: &AppHandle<R>, job: u64) -> Result<Option<(Update, Vec<u8>)>, Failure> {
    let found = fetch(app).await.map_err(|()| Failure::Network)?;
    record_check(app, found.as_ref().map(|u| u.version.as_str()));
    let Some(update) = found else { return Ok(None) };
    let updates = app.state::<Updates>();
    if !updates.source.allows(update.download_url.as_str()) {
        return Err(Failure::Verify);
    }
    let max = updates.limits.max;
    let too_big = AtomicBool::new(false);
    let (mut got, mut shown) = (0u64, 0u64);
    let bytes = {
        let mut download = std::pin::pin!(update.download(
            |chunk, total| {
                got += chunk as u64;
                if got > max || total.is_some_and(|t| t > max) {
                    too_big.store(true, Ordering::Relaxed);
                } else if shown == 0 || got - shown >= PROGRESS_STEP || Some(got) == total {
                    shown = got;
                    let mut inner = updates.lock();
                    if inner.job == job {
                        set(app, &mut inner, UpdateState::Downloading { version: update.version.clone(), got, total });
                    }
                }
            },
            || {},
        ));
        // Eklenti indirmeyi ortasında durduramıyor: sınır aşılınca gelecek (future) burada bırakılır.
        std::future::poll_fn(|cx| {
            let out = download.as_mut().poll(cx);
            if too_big.load(Ordering::Relaxed) {
                return Poll::Ready(Err(Failure::Network));
            }
            out.map(|result| result.map_err(failure))
        })
        .await?
    };
    Ok(Some((update, bytes)))
}

/// Bekleyen kurucuyu başlatır; gerçek kurulumda dönmez. Yalnız `windows::exit_or_install` çağırır.
pub(crate) fn install<R: Runtime>(app: &AppHandle<R>) -> Result<(), ()> {
    let updates = app.state::<Updates>();
    let pending = updates.lock().pending.take();
    let result = match pending {
        None => Err(Failure::Install),
        Some((update, bytes)) => match &updates.source {
            #[cfg(debug_assertions)]
            Source::Test(t) if t.fail_install => Err(Failure::Install),
            #[cfg(debug_assertions)]
            Source::Test(TestSource { marker: Some(marker), .. }) => update
                .verify(&bytes)
                .map_err(failure)
                .and_then(|()| std::fs::write(marker, &update.version).map_err(|_| Failure::Install)),
            _ => update.install(&bytes).map_err(failure),
        },
    };
    result.map_err(|kind| {
        let kind = if kind == Failure::Verify { kind } else { Failure::Install };
        set(app, &mut updates.lock(), UpdateState::Failed { kind });
    })
}

/// "Güncelle": yeniden denetler, adresi sınar, belleğe indirir. Aynı anda tek indirme.
/// Hazırsa yeniden indirmez, pencereleri kapatıp kurmaya başlar (`window` sona kalır).
fn download<R: Runtime>(app: &AppHandle<R>, window: &str) -> Started {
    let stored = app.state::<Store>().settings().update_found;
    let updates = app.state::<Updates>();
    let mut inner = updates.lock();
    let found = match &inner.state {
        UpdateState::Downloading { .. } => return STARTED,
        UpdateState::Ready { .. } => {
            // Kilit sırası: updates → windows. Denetim, başlayan sıranın kurucusunu atamaz.
            let windows = app.state::<Windows>();
            let start = windows.lock().begin_install(window);
            drop(inner);
            let reason = match start {
                Start::Busy => Some("busy"),
                // Bekleme hiç kurulmadı: bir pencere açılıyor ya da yedeği bekleniyor.
                Start::Nothing if !windows.install_pending() => Some("opening"),
                _ => None,
            };
            crate::windows::apply_start(app, start);
            return reason.map_or(STARTED, |reason| Started { started: false, reason: Some(reason) });
        }
        UpdateState::Available { version } => Some(version.clone()),
        _ => stored,
    };
    let Some(found) = found else { return STARTED };
    inner.job += 1;
    let job = inner.job;
    set(app, &mut inner, UpdateState::Downloading { version: found, got: 0, total: None });
    let app = app.clone();
    inner.task = Some(tauri::async_runtime::spawn(async move {
        let result = package(&app, job).await;
        let updates = app.state::<Updates>();
        let mut inner = updates.lock();
        if inner.job != job {
            return;
        }
        inner.task = None;
        let state = match result {
            Ok(Some((update, bytes))) => {
                let version = update.version.clone();
                inner.pending = Some((update, bytes));
                UpdateState::Ready { version }
            }
            Ok(None) => UpdateState::Idle,
            Err(kind) => UpdateState::Failed { kind },
        };
        set(&app, &mut inner, state);
    }));
    STARTED
}

/// İndirmeden vazgeçer. Hata kapanınca: doğrulama hatası `Idle`'a, ötekiler bulunan sürüme döner.
fn cancel<R: Runtime>(app: &AppHandle<R>) {
    let stored = app.state::<Store>().settings().update_found;
    let updates = app.state::<Updates>();
    let mut inner = updates.lock();
    match inner.state.clone() {
        UpdateState::Downloading { version, .. } => {
            inner.job += 1;
            if let Some(task) = inner.task.take() {
                task.abort();
            }
            set(app, &mut inner, UpdateState::Available { version });
        }
        UpdateState::Failed { kind } => {
            let state = stored.filter(|_| kind != Failure::Verify).map_or(UpdateState::Idle, |version| UpdateState::Available { version });
            set(app, &mut inner, state);
        }
        _ => {}
    }
}

#[tauri::command]
pub(crate) fn update_state(updates: State<'_, Updates>) -> UpdateState {
    updates.lock().state.clone()
}

#[tauri::command]
pub(crate) async fn update_check_now(app: AppHandle) -> CheckResult {
    check(&app).await
}

#[tauri::command]
pub(crate) fn update_download(app: AppHandle, window: tauri::Window) -> Started {
    download(&app, window.label())
}

#[tauri::command]
pub(crate) fn update_cancel(app: AppHandle) {
    cancel(&app);
}

/// Adresi Rust kurar; `openLinks` kapalı olsa da açılır.
#[tauri::command]
pub(crate) fn update_open_release(store: State<'_, Store>) -> Result<(), ErrorDto> {
    let Some(found) = store.settings().update_found else { return Ok(()) };
    tauri_plugin_opener::open_url(format!("{RELEASES}/tag/v{found}"), None::<&str>).map_err(|_| ErrorDto::code("internal"))
}

#[tauri::command]
pub(crate) fn update_take_notes(updates: State<'_, Updates>) -> Option<String> {
    updates.lock().notes.take()
}

#[tauri::command]
pub(crate) fn update_notes_shown(app: AppHandle, store: State<'_, Store>) {
    let current = app.package_info().version.to_string();
    let _ = store.record(|s| s.last_run_version = Some(current));
}

#[cfg(test)]
#[path = "update_tests.rs"]
mod tests;
