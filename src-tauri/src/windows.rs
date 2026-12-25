use crate::dto::ErrorDto;
use crate::ocr_cmds::Readers;
use crate::pending::PendingPaths;
use crate::store::{Store, Theme};
use crate::window_state::{self, WindowRect, WindowState};
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;
use tauri::async_runtime::{spawn, spawn_blocking, JoinHandle};
use tauri::{AppHandle, Emitter, Manager, Runtime, WebviewWindow, Window};

/// Çıkışta okuyucuların en uzun beklenişi.
pub(crate) const READERS_LIMIT: Duration = Duration::from_secs(3);
const MIN_WIDTH: u32 = 960;
const MIN_HEIGHT: u32 = 700;
/// `update-close` gönderilen pencere bu sürede ne kapanmaya başlar ne ret gönderirse bekleme düşer.
const CLOSE_ANSWER_LIMIT: Duration = Duration::from_secs(10);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    Opening,
    Open,
    Closing,
    Gone,
}

struct WinState {
    phase: Phase,
    normal: Option<WindowRect>,
    maximized: bool,
    previous_focus: Option<String>,
    /// Süren iş var (yazdırma, OCR, dönüştürme, birleştirme/bölme/tarama): kurulum için kapatmaya başlanmaz.
    busy: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Route {
    Notify(String),
    Replace,
    Exit,
    /// Güncelleme: bu pencereden kapanması istenir (etiket, soru sırası).
    AskClose(String, u64),
}

/// "Güncelle" basışının sonucu.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Start {
    Ask(String, u64),
    /// Sıra zaten sürüyor: sorulan pencere öne gelir.
    Front(String),
    Busy,
    Nothing,
}

/// Bekleyen kurulum: pencereler tek tek kapanınca kurucu başlar. Kurucunun baytları `update.rs`'te.
struct Install {
    /// "Güncelle"ye basılan pencere sona kalır.
    last: String,
    asked: Option<(String, u64)>,
}

pub(crate) struct WindowStates {
    next: u64,
    entries: HashMap<String, WinState>,
    last_focused: Option<String>,
    waiting: Vec<String>,
    replacement: bool,
    cleaning: usize,
    exit_deferred: bool,
    install: Option<Install>,
    asks: u64,
}

#[derive(Default)]
pub(crate) struct Windows(Mutex<WindowStates>);

impl Default for WindowStates {
    fn default() -> Self {
        Self {
            next: 2,
            entries: HashMap::from([("main".into(), WinState::opening())]),
            last_focused: None,
            waiting: Vec::new(),
            replacement: false,
            cleaning: 0,
            exit_deferred: false,
            install: None,
            asks: 0,
        }
    }
}

impl WinState {
    fn opening() -> Self {
        Self {
            phase: Phase::Opening,
            normal: None,
            maximized: false,
            previous_focus: None,
            busy: false,
        }
    }
}

impl Windows {
    pub(crate) fn lock(&self) -> MutexGuard<'_, WindowStates> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn next_label(&self) -> String {
        let mut state = self.lock();
        let label = format!("w{}", state.next);
        state.next += 1;
        state.install = None;
        state.entries.insert(label.clone(), WinState::opening());
        label
    }

    pub(crate) fn file_target(&self) -> Option<String> {
        self.lock().file_target()
    }

    pub(crate) fn is_open(&self, label: &str) -> bool {
        self.lock().phase(label) == Some(Phase::Open)
    }

    pub(crate) fn defer_exit(&self) -> bool {
        let mut state = self.lock();
        let pending = state.cleaning > 0 || state.replacement || state.has_live_windows();
        state.exit_deferred |= pending;
        pending
    }

    pub(crate) fn install_pending(&self) -> bool {
        self.lock().install.is_some()
    }

    pub(crate) fn take_paths(&self, label: &str, pending: &PendingPaths) -> Vec<String> {
        let state = self.lock();
        if state.phase(label) == Some(Phase::Open) {
            pending.take(label)
        } else {
            Vec::new()
        }
    }

    pub(crate) fn destroyed(
        &self,
        label: &str,
        pending: &PendingPaths,
        write: impl FnOnce(WindowState),
    ) -> bool {
        // Disk sırası yok olma sırasını izler.
        let mut state = self.lock();
        let Some(entry) = state.entries.get_mut(label).filter(|entry| entry.phase != Phase::Gone) else {
            return false;
        };
        if matches!(entry.phase, Phase::Open | Phase::Closing) {
            if let Some(normal) = entry.normal {
                write(WindowState {
                    normal,
                    maximized: entry.maximized,
                });
            }
        }
        entry.phase = Phase::Gone;
        if state.last_focused.as_deref() == Some(label) {
            state.last_focused = None;
        }
        state.cleaning += 1;
        state.waiting.extend(pending.take(label));
        true
    }

    pub(crate) fn finish_destroyed(
        &self,
        pending: &PendingPaths,
        clean: impl FnOnce(),
        dispatch: impl FnOnce(Option<Route>),
    ) {
        struct Guard<'a, F: FnOnce(Option<Route>)> {
            windows: &'a Windows,
            pending: &'a PendingPaths,
            dispatch: Option<F>,
        }

        impl<F: FnOnce(Option<Route>)> Drop for Guard<'_, F> {
            fn drop(&mut self) {
                let route = {
                    let mut state = self.windows.lock();
                    state.cleaning -= 1;
                    let waiting = state.route_waiting(self.pending);
                    // Bekleyen dosya bir pencereye gidiyor: kurulum beklemez.
                    if waiting.is_some() {
                        state.install = None;
                    }
                    waiting.or_else(|| state.exit_if_idle()).or_else(|| state.next_ask())
                };
                if let Some(dispatch) = self.dispatch.take() {
                    dispatch(route);
                }
            }
        }

        // Temizlik paniklese de dosya kuyruğu ve çıkış beklemesin.
        let _guard = Guard { windows: self, pending, dispatch: Some(dispatch) };
        clean();
    }
}

impl WindowStates {
    pub(crate) fn phase(&self, label: &str) -> Option<Phase> {
        self.entries.get(label).map(|entry| entry.phase)
    }

    fn file_target(&self) -> Option<String> {
        self.last_focused
            .as_ref()
            .filter(|label| self.phase(label) == Some(Phase::Open))
            .or_else(|| self.first_open())
            .cloned()
    }

    fn first_open(&self) -> Option<&String> {
        self.entries
            .iter()
            .filter(|(_, entry)| entry.phase == Phase::Open)
            .map(|(label, _)| label)
            .min_by_key(|label| order(label))
    }

    fn alive(&self, label: &str) -> bool {
        self.phase(label).is_some_and(|phase| phase != Phase::Gone)
    }

    /// Canlı bir pencerede iş sürerken, açılmakta olan ya da yedek pencere varken başlamaz.
    pub(crate) fn begin_install(&mut self, last: &str) -> Start {
        if let Some(install) = &self.install {
            return install.asked.as_ref().map_or(Start::Nothing, |(label, _)| Start::Front(label.clone()));
        }
        if self.entries.values().any(|e| e.busy && e.phase != Phase::Gone) {
            return Start::Busy;
        }
        if self.replacement || self.entries.values().any(|e| e.phase == Phase::Opening) {
            return Start::Nothing;
        }
        self.install = Some(Install { last: last.to_owned(), asked: None });
        match self.next_ask() {
            Some(Route::AskClose(label, id)) => Start::Ask(label, id),
            _ => Start::Nothing,
        }
    }

    pub(crate) fn set_busy(&mut self, label: &str, busy: bool) {
        if let Some(entry) = self.entries.get_mut(label) {
            entry.busy = busy;
        }
    }

    /// Geç gelen `update-close` elensin: yalnız bu sırayla sorulan pencere kapanmaya başlar.
    fn is_asked(&self, label: &str, id: u64) -> bool {
        self.install.as_ref().and_then(|i| i.asked.as_ref()).is_some_and(|(l, n)| l == label && *n == id)
    }

    /// Sorulan pencere yok olduysa sıradakini seçer.
    fn next_ask(&mut self) -> Option<Route> {
        let install = self.install.as_ref()?;
        if install.asked.as_ref().is_some_and(|(label, _)| self.alive(label)) {
            return None;
        }
        let target = self
            .entries
            .keys()
            .filter(|label| self.alive(label) && **label != install.last)
            .min_by_key(|label| order(label))
            .cloned()
            .or_else(|| self.alive(&install.last).then(|| install.last.clone()))?;
        self.asks += 1;
        let id = self.asks;
        self.install.as_mut()?.asked = Some((target.clone(), id));
        Some(Route::AskClose(target, id))
    }

    /// Sorulan pencere reddetti: bekleme düşer, durum `Ready` kalır.
    fn close_refused(&mut self, label: &str) {
        if self.install.as_ref().and_then(|i| i.asked.as_ref()).is_some_and(|(asked, _)| asked == label) {
            self.install = None;
        }
    }

    fn ask_timed_out(&mut self, label: &str, id: u64) {
        if self.is_asked(label, id) && self.phase(label) == Some(Phase::Open) {
            self.install = None;
        }
    }

    /// Süreç bitebilir mi; bitiyorsa kurulum bekliyor muydu.
    fn take_exit(&mut self) -> Option<bool> {
        if self.cleaning > 0 || self.replacement || self.has_live_windows() {
            return None;
        }
        self.exit_deferred = false;
        Some(self.install.take().is_some())
    }

    pub(crate) fn focus(&mut self, label: &str) {
        if let Some(entry) = self.entries.get_mut(label).filter(|entry| entry.phase != Phase::Gone) {
            if entry.phase == Phase::Opening && self.last_focused.as_deref() != Some(label) {
                entry.previous_focus = self.last_focused.clone();
            }
            self.last_focused = Some(label.to_owned());
        }
    }

    pub(crate) fn observed(&self, label: &str) -> Option<WindowState> {
        let entry = self.entries.get(label)?;
        Some(WindowState {
            normal: entry.normal?,
            maximized: entry.maximized,
        })
    }

    pub(crate) fn observe(&mut self, label: &str, state: WindowState) {
        if let Some(entry) = self
            .entries
            .get_mut(label)
            .filter(|e| e.phase != Phase::Gone)
        {
            entry.normal = Some(state.normal);
            entry.maximized = state.maximized;
        }
    }

    pub(crate) fn open(&mut self, label: &str) -> bool {
        if let Some(entry) = self
            .entries
            .get_mut(label)
            .filter(|e| e.phase != Phase::Gone)
        {
            entry.phase = Phase::Open;
            true
        } else {
            false
        }
    }

    fn rollback(&mut self, label: &str) {
        let removed = self.entries.remove(label);
        if self.last_focused.as_deref() == Some(label) {
            self.last_focused = removed
                .and_then(|entry| entry.previous_focus)
                .filter(|previous| self.phase(previous).is_some_and(|phase| phase != Phase::Gone));
        }
    }

    pub(crate) fn retire(&mut self, label: &str, pending: &PendingPaths) -> Option<Route> {
        let entry = self.entries.get_mut(label)?;
        if entry.phase != Phase::Open {
            return None;
        }
        entry.phase = Phase::Closing;
        if let Some(target) = self.first_open() {
            pending
                .move_all(label, target)
                .then(|| Route::Notify(target.clone()))
        } else {
            self.waiting.extend(pending.take(label));
            None
        }
    }

    fn enqueue(&mut self, path: String, pending: &PendingPaths) -> Option<Route> {
        self.install = None;
        if let Some(target) = self.file_target() {
            pending.push(&target, path);
            Some(Route::Notify(target))
        } else {
            self.waiting.push(path);
            self.replace_if_needed()
        }
    }

    fn has_live_windows(&self) -> bool {
        self.entries.values().any(|entry| entry.phase != Phase::Gone)
    }

    fn exit_if_idle(&self) -> Option<Route> {
        (self.exit_deferred && self.cleaning == 0 && !self.replacement && !self.has_live_windows()).then_some(Route::Exit)
    }

    fn replace_if_needed(&mut self) -> Option<Route> {
        if self.waiting.is_empty() || self.replacement || self.cleaning > 0 || self.has_live_windows() {
            return None;
        }
        self.replacement = true;
        self.install = None;
        Some(Route::Replace)
    }

    fn route_waiting(&mut self, pending: &PendingPaths) -> Option<Route> {
        self.deliver_waiting(None, pending).or_else(|| self.replace_if_needed())
    }

    fn complete_replacement(
        &mut self,
        opened: Option<&str>,
        pending: &PendingPaths,
    ) -> (Option<Route>, Option<String>) {
        self.replacement = false;
        let Some(label) = opened else {
            if self.file_target().is_some() {
                return (self.deliver_waiting(None, pending), None);
            }
            self.waiting.clear();
            let live = self.entries.iter()
                .find(|(_, entry)| entry.phase != Phase::Gone)
                .map(|(label, _)| label.clone());
            return (self.exit_if_idle(), live);
        };
        let route = self.deliver_waiting(Some(label), pending)
            .or_else(|| self.replace_if_needed())
            .or_else(|| self.exit_if_idle());
        (route, None)
    }

    fn deliver_waiting(
        &mut self,
        preferred: Option<&str>,
        pending: &PendingPaths,
    ) -> Option<Route> {
        if self.waiting.is_empty() || self.cleaning > 0 || self.replacement {
            return None;
        }
        let label = preferred
            .filter(|label| self.phase(label) == Some(Phase::Open))
            .map(str::to_owned)
            .or_else(|| self.file_target())?;
        pending.extend(&label, std::mem::take(&mut self.waiting));
        Some(Route::Notify(label))
    }
}

fn order(label: &str) -> u64 {
    label.strip_prefix('w').and_then(|n| n.parse().ok()).unwrap_or(1)
}

fn work_area_index(source: Option<WindowRect>, areas: &[WindowRect]) -> Option<usize> {
    let overlap = |a: i32, size_a: u32, b: i32, size_b: u32| {
        let (a, b) = (i64::from(a), i64::from(b));
        ((a + i64::from(size_a)).min(b + i64::from(size_b)) - a.max(b)).max(0) as u64
    };
    let mut best = None;
    let mut best_overlap = 0;
    for (index, area) in areas
        .iter()
        .enumerate()
        .filter(|(_, area)| area.has_valid_size())
    {
        let area_overlap = source.map_or(0, |r| {
            overlap(r.x, r.width, area.x, area.width) * overlap(r.y, r.height, area.y, area.height)
        });
        if best.is_none() || area_overlap > best_overlap {
            best = Some(index);
            best_overlap = area_overlap;
        }
    }
    best
}

pub(crate) fn new_rect(
    source: Option<WindowRect>,
    scale: f64,
    work_areas: &[WindowRect],
) -> WindowRect {
    let scaled = |logical| (f64::from(logical) * scale).round() as u32;
    let min_width = scaled(MIN_WIDTH);
    let min_height = scaled(MIN_HEIGHT);
    let area = work_area_index(source, work_areas).map(|index| work_areas[index]);
    let offset = scaled(32_u32) as i32;
    let mut rect = source.map_or(
        WindowRect {
            x: 0,
            y: 0,
            width: scaled(1280),
            height: scaled(800),
        },
        |r| WindowRect {
            x: r.x.saturating_add(offset),
            y: r.y.saturating_add(offset),
            ..r
        },
    );
    rect.width = rect
        .width
        .min(area.map_or(u32::MAX, |r| r.width))
        .max(min_width);
    rect.height = rect
        .height
        .min(area.map_or(u32::MAX, |r| r.height))
        .max(min_height);
    if let Some(area) = area {
        let room_x = area.width.saturating_sub(rect.width) as i32;
        let room_y = area.height.saturating_sub(rect.height) as i32;
        if area.width < min_width || area.height < min_height {
            (rect.x, rect.y) = (area.x, area.y);
        } else if source.is_some() {
            rect.x = rect.x.clamp(area.x, area.x.saturating_add(room_x));
            rect.y = rect.y.clamp(area.y, area.y.saturating_add(room_y));
        } else {
            rect.x = area.x.saturating_add(room_x / 2);
            rect.y = area.y.saturating_add(room_y / 2);
        }
    }
    rect
}

fn placement(app: &AppHandle, source: Option<WindowRect>) -> WindowRect {
    let mut monitors = app.available_monitors().unwrap_or_default();
    if let Ok(Some(primary)) = app.primary_monitor() {
        if let Some(index) = monitors
            .iter()
            .position(|m| m.position() == primary.position())
        {
            monitors.swap(0, index);
        }
    }
    let areas: Vec<_> = monitors
        .iter()
        .map(|m| {
            let area = m.work_area();
            WindowRect::new(area.position, area.size)
        })
        .collect();
    let scale = work_area_index(source, &areas).map_or(1.0, |i| monitors[i].scale_factor());
    new_rect(source, scale, &areas)
}

// Oluşturucu ve yıkıcı dışarıdan verilir; böylece hata yolu pencere açmadan sınanır.
fn spawn_with_rollback<W>(
    windows: &Windows,
    create: impl FnOnce(&str, &mut Option<W>) -> Result<(), ErrorDto>,
    destroy: impl FnOnce(&str, Option<W>),
) -> Result<String, ErrorDto> {
    let label = windows.next_label();
    let mut window = None;
    // Yarım kalan pencere (örn. show hatası) Opening'de takılı kalmasın.
    if let Err(error) = create(&label, &mut window) {
        windows.lock().rollback(&label);
        destroy(&label, window);
        return Err(error);
    }
    Ok(label)
}

pub(crate) fn spawn_window(
    app: AppHandle,
    source: Option<String>,
) -> JoinHandle<Result<String, ErrorDto>> {
    spawn_blocking(move || {
        let windows = app.state::<Windows>();
        spawn_with_rollback(
            &windows,
            |label, window| {
                let mut config = app
                    .config()
                    .app
                    .windows
                    .iter()
                    .find(|c| c.label == "main")
                    .cloned()
                    .ok_or_else(|| ErrorDto::code("internal"))?;
                config.label = label.to_owned();
                config.visible = false;
                config.min_width = Some(f64::from(MIN_WIDTH));
                config.min_height = Some(f64::from(MIN_HEIGHT));
                let normal = source
                    .as_deref()
                    .and_then(|label| windows.lock().observed(label))
                    .map(|s| s.normal);
                let rect = placement(&app, normal);
                let created = tauri::WebviewWindowBuilder::from_config(&app, &config)
                    .and_then(|builder| builder.build())
                    .map_err(|_| ErrorDto::code("internal"))?;
                let w = window.insert(created);
                window_state::set_client_rect(w, rect).map_err(|_| ErrorDto::code("internal"))?;
                window_state::track(w);
                // Odak olayı build sırasında, dinleyici eklenmeden önce gelir; yeni pencereyi elle kaydet.
                windows.lock().focus(label);
                apply_backdrop(w, &app.state::<Store>());
                w.show().map_err(|_| ErrorDto::code("internal"))?;
                activate(&app, label)
                    .then_some(())
                    .ok_or_else(|| ErrorDto::code("internal"))
            },
            |label, window| {
                if let Some(w) = window.or_else(|| app.get_webview_window(label)) {
                    let _ = w.destroy();
                }
            },
        )
    })
}

fn apply_backdrop(window: &WebviewWindow, store: &Store) {
    let settings = store.settings();
    let theme = match settings.theme {
        Theme::Light => tauri::Theme::Light,
        Theme::Dark => tauri::Theme::Dark,
        Theme::System => window.theme().unwrap_or(tauri::Theme::Light),
    };
    crate::backdrop::set_window_backdrop(window.as_ref().window(), settings.backdrop, theme);
}

pub(crate) fn activate(app: &AppHandle, label: &str) -> bool {
    let windows = app.state::<Windows>();
    let pending = app.state::<PendingPaths>();
    let route = {
        let mut state = windows.lock();
        if !state.open(label) {
            return false;
        }
        state.deliver_waiting(Some(label), &pending)
    };
    dispatch(app, route);
    true
}

pub(crate) fn bring_to_front<R: Runtime>(app: &AppHandle<R>, label: &str) {
    if let Some(window) = app.get_webview_window(label) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

pub(crate) fn open_path(app: &AppHandle, path: String) {
    let route = app
        .state::<Windows>()
        .lock()
        .enqueue(path, &app.state::<PendingPaths>());
    if let Some(Route::Notify(label)) = &route {
        notify(app, label);
        bring_to_front(app, label);
    } else {
        dispatch(app, route);
    }
}

fn notify(app: &AppHandle, label: &str) {
    let _ = app.emit_to(label, "open-path", ());
}

pub(crate) fn notify_open_failed(app: &AppHandle, label: &str) {
    let _ = app.emit_to(label, "window-open-failed", ());
}

pub(crate) fn dispatch(app: &AppHandle, route: Option<Route>) {
    match route {
        Some(Route::Notify(label)) => notify(app, &label),
        Some(Route::Replace) => {
            let app = app.clone();
            spawn(async move {
                let result = spawn_window(app.clone(), None).await;
                let windows = app.state::<Windows>();
                let pending = app.state::<PendingPaths>();
                let opened = result.as_ref().ok().and_then(|r| r.as_ref().ok());
                let (route, failure_target) = windows.lock().complete_replacement(opened.map(String::as_str), &pending);
                if let Some(label) = failure_target {
                    if app.get_webview_window(&label).is_some() {
                        notify_open_failed(&app, &label);
                    } else if let Some(other) = app.webview_windows().into_keys().next() {
                        notify_open_failed(&app, &other);
                    }
                }
                if let Some(Route::Notify(label)) = &route {
                    notify(&app, label);
                    bring_to_front(&app, label);
                } else {
                    dispatch(&app, route);
                }
            });
        }
        Some(Route::Exit) => exit_or_install(app),
        Some(Route::AskClose(label, id)) => ask_close(app, label, id),
        None => {}
    }
}

/// Uygulamanın bittiği ve kurulumun başladığı tek yer: canlı pencere, temizlik ya da yedek pencere yokken.
pub(crate) fn exit_or_install(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(install) = handle.state::<Windows>().lock().take_exit() else { return };
        // Süreç bitmeden ya da kurucu başlamadan Tesseract içinde iş parçacığı kalmasın.
        handle.state::<Readers>().close_all(READERS_LIMIT);
        // Gerçek kurulum başlarsa eklenti süreci kendisi kapatır ve buraya dönülmez.
        if !install || crate::update::install(&handle).is_ok() {
            handle.exit(0);
            return;
        }
        // Kurucu başlatılamadı: söylemek için pencere açılır.
        let app = handle.clone();
        spawn(async move {
            if !matches!(spawn_window(app.clone(), None).await, Ok(Ok(_))) {
                app.exit(0);
            }
        });
    });
}

/// `begin_install` sonucunu pencerelere uygular.
pub(crate) fn apply_start<R: Runtime>(app: &AppHandle<R>, start: Start) {
    match start {
        Start::Ask(label, id) => ask_close(app, label, id),
        Start::Front(label) => bring_to_front(app, &label),
        Start::Busy | Start::Nothing => {}
    }
}

fn ask_close<R: Runtime>(app: &AppHandle<R>, label: String, id: u64) {
    bring_to_front(app, &label);
    let _ = app.emit_to(label.as_str(), "update-close", id);
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(CLOSE_ANSWER_LIMIT);
        app.state::<Windows>().lock().ask_timed_out(&label, id);
    });
}

#[tauri::command]
pub(crate) fn update_close_begin(window: Window, id: u64) -> bool {
    window.state::<Windows>().lock().is_asked(window.label(), id)
}

#[tauri::command]
pub(crate) fn window_busy(window: Window, busy: bool) {
    window.state::<Windows>().lock().set_busy(window.label(), busy);
}

/// Süren iş ya da açık soru: bekleme düşer.
#[tauri::command]
pub(crate) fn update_close_refused(window: Window) {
    window.state::<Windows>().lock().close_refused(window.label());
}

#[tauri::command]
pub(crate) async fn new_window(app: AppHandle, window: Window) -> Result<(), ErrorDto> {
    open_new_window(app, Some(window.label().to_owned())).await
}

pub(crate) async fn open_new_window(app: AppHandle, source: Option<String>) -> Result<(), ErrorDto> {
    let result = spawn_window(app.clone(), source)
        .await
        .map_err(|_| ErrorDto::code("internal"))
        .and_then(|result| result);
    if result.is_err() {
        let route = {
            let windows = app.state::<Windows>();
            let mut state = windows.lock();
            state.route_waiting(&app.state::<PendingPaths>()).or_else(|| state.exit_if_idle())
        };
        dispatch(&app, route);
    }
    result.map(|_| ())
}

#[tauri::command]
pub(crate) fn window_closing(window: Window) {
    let app = window.app_handle();
    let route = app.state::<Windows>().lock().retire(
        window.label(),
        &app.state::<PendingPaths>(),
    );
    dispatch(app, route);
}

#[tauri::command]
pub(crate) fn window_open(window: Window) {
    let app = window.app_handle();
    let windows = app.state::<Windows>();
    let route = {
        let mut state = windows.lock();
        // Kapanış sürdürülmedi.
        state.install = None;
        if state.phase(window.label()) != Some(Phase::Closing) {
            return;
        }
        state.open(window.label());
        state.deliver_waiting(Some(window.label()), &app.state::<PendingPaths>())
    };
    dispatch(app, route);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32, width: u32, height: u32) -> WindowRect {
        WindowRect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn labels_are_sequential_and_not_reused() {
        let windows = Windows::default();
        assert_eq!(windows.next_label(), "w2");
        let w3 = windows.next_label();
        windows.lock().rollback(&w3);
        assert_eq!(windows.next_label(), "w4");
    }

    #[test]
    fn new_rect_adds_32_scaled() {
        assert_eq!(
            new_rect(
                Some(rect(50, 60, 1500, 1000)),
                1.25,
                &[rect(0, 0, 2560, 1440)]
            ),
            rect(90, 100, 1500, 1000),
        );
    }

    #[test]
    fn new_rect_clamps_to_work_area() {
        let areas = [rect(0, 0, 1920, 1040), rect(-1600, 20, 1600, 1100)];
        assert_eq!(
            new_rect(Some(rect(700, 260, 1220, 780)), 1.0, &areas),
            rect(700, 260, 1220, 780),
        );
        assert_eq!(
            new_rect(Some(rect(-1350, 70, 1300, 980)), 1.5, &areas),
            rect(-1440, 70, 1440, 1050),
        );
        assert_eq!(
            new_rect(Some(rect(10, 5, 2200, 1200)), 1.0, &areas),
            areas[0],
        );
    }

    #[test]
    fn new_rect_keeps_minimum_in_small_work_area() {
        assert_eq!(
            new_rect(None, 1.25, &[rect(-800, 40, 800, 680)]),
            rect(-800, 40, 1200, 875),
        );
        assert_eq!(
            new_rect(
                Some(rect(-790, 100, 1200, 875)),
                1.25,
                &[rect(-800, 40, 800, 1100)]
            ),
            rect(-800, 40, 1200, 875),
        );
    }

    #[test]
    fn new_rect_default_without_source() {
        assert_eq!(
            new_rect(None, 1.0, &[rect(20, 40, 1920, 1040)]),
            rect(340, 160, 1280, 800),
        );
    }

    #[test]
    fn pending_moves_when_target_closes() {
        let windows = Windows::default();
        let pending = PendingPaths::new();
        let w2 = windows.next_label();
        let w3 = windows.next_label();
        windows.lock().open("main");
        windows.lock().open(&w2);
        windows.lock().open(&w3);
        windows.lock().focus(&w3);
        pending.push("main", "a.pdf".into());
        pending.push(&w2, "b.pdf".into());

        let mut state = windows.lock();
        assert_eq!(
            state.retire("main", &pending),
            Some(Route::Notify(w2.clone()))
        );
        assert!(pending.take("main").is_empty());
        assert!(pending.take(&w3).is_empty());
        assert_eq!(state.retire(&w3, &pending), None);
        drop(state);
        assert!(windows.destroyed(&w2, &pending, |_| {}));
        windows.finish_destroyed(&pending, || {}, |route| assert_eq!(route, None));
        assert_eq!(windows.file_target(), None);
        assert!(pending.take(&w2).is_empty());
        assert_eq!(windows.lock().enqueue("c.pdf".into(), &pending), None);
        assert!(windows.destroyed("main", &pending, |_| {}));
        windows.finish_destroyed(&pending, || {}, |route| assert_eq!(route, None));
        // Kuyruk son kapanışa kadar korunur.
        assert_eq!(windows.lock().waiting, ["b.pdf", "a.pdf", "c.pdf"]);
        assert!(windows.destroyed(&w3, &pending, |_| {}));
        windows.finish_destroyed(&pending, || {}, |route| assert_eq!(route, Some(Route::Replace)));
    }

    #[test]
    fn destroyed_cleanup_panic_releases_routing() {
        let windows = Windows::default();
        let pending = PendingPaths::new();
        windows.lock().open("main");
        pending.push("main", "a.pdf".into());
        assert!(windows.destroyed("main", &pending, |_| {}));

        let dispatched = std::sync::Mutex::new(None);
        let result = std::panic::catch_unwind(|| {
            windows.finish_destroyed(&pending, || panic!("temizlik sınaması"), |route| {
                *dispatched.lock().unwrap() = route;
            });
        });

        assert!(result.is_err());
        assert_eq!(windows.lock().cleaning, 0);
        assert_eq!(dispatched.into_inner().unwrap(), Some(Route::Replace));
        assert!(windows.lock().replacement);
    }

    #[test]
    fn replacement_after_owned_sessions_closed() {
        let windows = Windows::default();
        let pending = PendingPaths::new();
        let sessions = crate::sessions::Sessions::new();
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/small.pdf");
        windows.lock().open("main");
        let id = sessions.open(path.clone(), None, "main", |owner| windows.is_open(owner)).unwrap().0;
        pending.push("main", path.to_string_lossy().into_owned());
        assert!(windows.destroyed("main", &pending, |_| {}));
        assert!(!windows.is_open("main"));
        windows.finish_destroyed(
            &pending,
            || {
                assert!(!windows.lock().replacement);
                assert_eq!(sessions.close_owned("main"), [id]);
            },
            |route| assert_eq!(route, Some(Route::Replace)),
        );
        let label = windows.next_label();
        let mut state = windows.lock();
        state.open(&label);
        assert_eq!(state.complete_replacement(Some(&label), &pending), (Some(Route::Notify(label.clone())), None));
        drop(state);
        let queued = windows.take_paths(&label, &pending);
        assert_ne!(sessions.open(queued[0].clone().into(), None, &label, |owner| windows.is_open(owner)).unwrap().0, id);
    }

    #[test]
    fn failed_replacement_delivers_waiting_to_an_open_window_without_notice() {
        let pending = PendingPaths::new();
        let windows = Windows::default();
        assert!(windows.lock().open("main"));
        pending.push("main", "a.pdf".into());
        assert!(windows.destroyed("main", &pending, |_| {}));
        windows.finish_destroyed(&pending, || {}, |route| assert_eq!(route, Some(Route::Replace)));
        let w2 = windows.next_label();
        let mut state = windows.lock();
        assert!(state.open(&w2));

        assert_eq!(state.complete_replacement(None, &pending), (Some(Route::Notify(w2.clone())), None));
        assert!(!state.replacement);
        assert!(state.waiting.is_empty());
        assert_eq!(pending.take(&w2), ["a.pdf"]);
    }

    #[test]
    fn failed_replacement_keeps_waiting_until_other_window_cleanup_finishes() {
        let pending = PendingPaths::new();
        let windows = Windows::default();
        assert!(windows.lock().open("main"));
        pending.push("main", "a.pdf".into());
        assert!(windows.destroyed("main", &pending, |_| {}));
        windows.finish_destroyed(&pending, || {}, |route| assert_eq!(route, Some(Route::Replace)));

        let w2 = windows.next_label();
        let w3 = windows.next_label();
        assert!(windows.lock().open(&w2));
        assert!(windows.lock().open(&w3));
        pending.push(&w3, "b.pdf".into());
        assert!(windows.destroyed(&w3, &pending, |_| {}));
        windows.finish_destroyed(
            &pending,
            || {
                let mut state = windows.lock();
                assert_eq!(state.cleaning, 1);
                assert_eq!(state.complete_replacement(None, &pending), (None, None));
                assert!(!state.replacement);
                assert_eq!(state.waiting, ["a.pdf", "b.pdf"]);
                assert!(pending.take(&w2).is_empty());
            },
            |route| assert_eq!(route, Some(Route::Notify(w2.clone()))),
        );
        assert_eq!(windows.lock().cleaning, 0);
        assert!(windows.lock().waiting.is_empty());
        assert_eq!(windows.take_paths(&w2, &pending), ["a.pdf", "b.pdf"]);
    }

    #[test]
    fn failed_replacement_clears_waiting_and_allows_exit_without_a_live_window() {
        let pending = PendingPaths::new();
        let windows = Windows::default();
        assert!(windows.lock().open("main"));
        pending.push("main", "a.pdf".into());
        assert!(windows.destroyed("main", &pending, |_| {}));
        assert!(windows.defer_exit());
        windows.finish_destroyed(&pending, || {}, |route| assert_eq!(route, Some(Route::Replace)));

        let mut state = windows.lock();
        assert_eq!(state.complete_replacement(None, &pending), (Some(Route::Exit), None));
        assert!(!state.replacement);
        assert!(state.waiting.is_empty());
    }

    #[test]
    fn failed_replacement_notifies_a_live_closing_window_without_delivering_paths() {
        let pending = PendingPaths::new();
        let mut state = WindowStates::default();
        assert_eq!(state.enqueue("a.pdf".into(), &pending), None);
        assert!(state.open("main"));
        assert_eq!(state.retire("main", &pending), None);
        state.replacement = true;

        assert_eq!(state.complete_replacement(None, &pending), (None, Some("main".into())));
        assert!(state.waiting.is_empty());
        assert!(pending.take("main").is_empty());
    }

    #[test]
    fn moved_path_does_not_reuse_closing_owner_session() {
        let windows = Windows::default();
        let pending = PendingPaths::new();
        let sessions = crate::sessions::Sessions::new();
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/small.pdf");
        let w2 = windows.next_label();
        windows.lock().open("main");
        windows.lock().open(&w2);
        let open = |owner| sessions.open(path.clone(), None, owner, |label| windows.is_open(label));
        let id = open("main").unwrap().0;
        pending.push("main", path.to_string_lossy().into_owned());
        assert_eq!(windows.lock().retire("main", &pending), Some(Route::Notify(w2.clone())));
        assert_eq!(windows.take_paths(&w2, &pending), [path.to_string_lossy()]);
        let err = open(&w2).unwrap_err();
        assert_eq!(err.error.code, "open_in_other_window");
        assert_eq!(err.other, Some(("main".into(), id)));
        assert!(windows.destroyed("main", &pending, |_| {}));
        windows.finish_destroyed(&pending, || assert_eq!(sessions.close_owned("main"), [id]), |_| {});
        assert_ne!(open(&w2).unwrap().0, id);
    }

    #[test]
    fn no_second_replacement_while_opening() {
        let windows = Windows::default();
        let pending = PendingPaths::new();
        windows.lock().open("main");
        let opening = windows.next_label();
        assert!(windows.destroyed("main", &pending, |_| {}));
        windows.finish_destroyed(&pending, || {}, |route| assert_eq!(route, None));
        let mut state = windows.lock();
        assert_eq!(state.enqueue("a.pdf".into(), &pending), None);
        assert!(!state.replacement);
        state.open(&opening);
        assert_eq!(state.deliver_waiting(Some(&opening), &pending), Some(Route::Notify(opening.clone())));
        assert_eq!(pending.take(&opening), ["a.pdf"]);
    }

    #[test]
    fn closing_window_is_not_target_until_reopened() {
        let windows = Windows::default();
        let pending = PendingPaths::new();
        let w2 = windows.next_label();
        windows.lock().open("main");
        windows.lock().open(&w2);
        windows.lock().focus(&w2);
        assert_eq!(windows.file_target().as_deref(), Some(w2.as_str()));
        assert_eq!(windows.lock().retire(&w2, &pending), None);
        assert_eq!(windows.file_target().as_deref(), Some("main"));
        windows.lock().open(&w2);
        assert_eq!(windows.file_target(), Some(w2));
    }

    #[test]
    fn closing_window_can_be_focused_before_reopening() {
        let windows = Windows::default();
        let pending = PendingPaths::new();
        let w2 = windows.next_label();
        let mut state = windows.lock();
        state.open("main");
        state.open(&w2);
        state.retire(&w2, &pending);
        state.focus("main");
        state.focus(&w2);
        assert_eq!(state.file_target().as_deref(), Some("main"));
        state.open(&w2);
        assert_eq!(state.file_target(), Some(w2));
    }

    #[test]
    fn opening_window_is_not_target() {
        let windows = Windows::default();
        let label = windows.next_label();
        windows.lock().focus(&label);
        assert_eq!(windows.file_target(), None);
        windows.lock().open(&label);
        assert_eq!(windows.file_target(), Some(label));
    }

    #[test]
    fn failed_spawn_rolls_back() {
        let windows = Windows::default();
        windows.lock().open("main");
        windows.lock().focus("main");
        let mut destroyed = None;
        let result = spawn_with_rollback(
            &windows,
            |label, window: &mut Option<u8>| {
                *window = Some(7);
                windows.lock().focus(label);
                Err(ErrorDto::code("internal"))
            },
            |label, window| destroyed = Some((label.to_owned(), window)),
        );
        assert!(result.is_err());
        assert_eq!(destroyed, Some(("w2".to_owned(), Some(7))));
        assert!(!windows.lock().entries.contains_key("w2"));
        assert_eq!(windows.lock().last_focused.as_deref(), Some("main"));
        assert_eq!(windows.file_target().as_deref(), Some("main"));
        assert_eq!(windows.next_label(), "w3");
    }

    #[test]
    fn window_state_writes_last_closed_serialized() {
        let windows = Windows::default();
        let pending = PendingPaths::new();
        let w2 = windows.next_label();
        let dir = crate::testtmp::dir("last-closed");
        let store = Store::load(dir.clone());
        let first = WindowState {
            maximized: false,
            normal: rect(0, 0, 1280, 800),
        };
        let last = WindowState {
            maximized: true,
            normal: rect(32, 32, 1280, 800),
        };
        windows.lock().open("main");
        windows.lock().open(&w2);
        windows.lock().observe("main", first);
        windows.lock().observe(&w2, last);
        let (windows, pending, store) = (&windows, &pending, &store);
        std::thread::scope(|scope| {
            let (entered, await_entry) = std::sync::mpsc::channel();
            let (release, await_release) = std::sync::mpsc::channel();
            let close = scope.spawn(move || {
                windows.destroyed("main", pending, |state| {
                    entered.send(()).unwrap();
                    await_release.recv().unwrap();
                    store.set_window_state(state).unwrap();
                });
            });
            await_entry.recv().unwrap();
            let locked_during_write = windows.0.try_lock().is_err();
            let next = scope.spawn(|| {
                windows.destroyed(&w2, pending, |state| store.set_window_state(state).unwrap());
            });
            release.send(()).unwrap();
            close.join().unwrap();
            next.join().unwrap();
            assert!(locked_during_write);
        });
        assert_eq!(Store::load(dir).window_state(), Some(last));
    }

    /// "main" ve istenen kadar ek pencere, hepsi açık.
    fn opened(extra: usize) -> (Windows, PendingPaths) {
        let windows = Windows::default();
        for _ in 0..extra {
            windows.next_label();
        }
        let mut state = windows.lock();
        for label in std::iter::once("main".to_owned()).chain((0..extra).map(|i| format!("w{}", i + 2))) {
            state.open(&label);
        }
        drop(state);
        (windows, PendingPaths::new())
    }

    fn begin(windows: &Windows, last: &str) -> Start {
        windows.lock().begin_install(last)
    }

    fn close(windows: &Windows, pending: &PendingPaths, label: &str) -> Option<Route> {
        assert!(windows.destroyed(label, pending, |_| {}));
        let mut routed = None;
        windows.finish_destroyed(pending, || {}, |route| routed = route);
        routed
    }

    fn asked(route: Option<Route>) -> (String, u64) {
        match route {
            Some(Route::AskClose(label, id)) => (label, id),
            other => panic!("soru bekleniyordu: {other:?}"),
        }
    }

    fn first(start: Start) -> (String, u64) {
        match start {
            Start::Ask(label, id) => (label, id),
            other => panic!("soru bekleniyordu: {other:?}"),
        }
    }

    #[test]
    fn windows_are_asked_one_by_one_and_the_pressing_one_is_last() {
        let (windows, pending) = opened(2);
        assert_eq!(first(begin(&windows, "main")).0, "w2");
        // İkinci basış yeni soru üretmez, sorulan pencereyi öne getirir.
        assert_eq!(begin(&windows, "w3"), Start::Front("w2".into()));
        assert_eq!(asked(close(&windows, &pending, "w2")).0, "w3");
        assert_eq!(asked(close(&windows, &pending, "w3")).0, "main");
        assert_eq!(windows.lock().take_exit(), None);
        assert_eq!(close(&windows, &pending, "main"), None);
        assert_eq!(windows.lock().take_exit(), Some(true));
    }

    #[test]
    fn pressing_window_closed_early_lets_the_others_finish() {
        let (windows, pending) = opened(1);
        assert_eq!(first(begin(&windows, "main")).0, "w2");
        assert_eq!(close(&windows, &pending, "main"), None);
        assert_eq!(close(&windows, &pending, "w2"), None);
        assert_eq!(windows.lock().take_exit(), Some(true));
    }

    #[test]
    fn install_waits_for_cleanup_in_both_exit_orders() {
        // Temizlik ExitRequested'ten sonra biter.
        let (windows, pending) = opened(0);
        begin(&windows, "main");
        assert!(windows.destroyed("main", &pending, |_| {}));
        assert!(windows.defer_exit());
        assert_eq!(windows.lock().take_exit(), None);
        let mut routed = None;
        windows.finish_destroyed(&pending, || {}, |route| routed = route);
        assert_eq!(routed, Some(Route::Exit));
        assert_eq!(windows.lock().take_exit(), Some(true));
        // Temizlik ExitRequested'ten önce biter.
        let (windows, pending) = opened(0);
        begin(&windows, "main");
        assert_eq!(close(&windows, &pending, "main"), None);
        assert!(!windows.defer_exit());
        assert!(windows.install_pending());
        assert_eq!(windows.lock().take_exit(), Some(true));
    }

    #[test]
    fn does_not_start_while_a_window_is_opening_or_being_replaced() {
        let (windows, _) = opened(0);
        windows.next_label();
        assert_eq!(begin(&windows, "main"), Start::Nothing);
        assert!(!windows.install_pending());
        let (windows, _) = opened(0);
        windows.lock().replacement = true;
        assert_eq!(begin(&windows, "main"), Start::Nothing);
        assert!(!windows.install_pending());
    }

    #[test]
    fn new_window_new_file_replacement_or_refusal_drops_the_wait() {
        let drops: [fn(&Windows, &PendingPaths); 4] = [
            |w, _| {
                w.next_label();
            },
            |w, p| {
                w.lock().enqueue("a.pdf".into(), p);
            },
            |w, p| {
                let mut state = w.lock();
                state.entries.clear();
                state.waiting.push("a.pdf".into());
                assert_eq!(state.route_waiting(p), Some(Route::Replace));
            },
            |w, _| w.lock().close_refused("main"),
        ];
        for drop_wait in drops {
            let (windows, pending) = opened(0);
            begin(&windows, "main");
            drop_wait(&windows, &pending);
            assert!(!windows.install_pending());
        }
        let (windows, _) = opened(1);
        begin(&windows, "main");
        // Sorulmayan pencerenin reddi beklemeye dokunmaz.
        windows.lock().close_refused("main");
        assert!(windows.install_pending());
    }

    #[test]
    fn any_busy_window_refuses_and_the_flag_dies_with_it() {
        let (windows, pending) = opened(1);
        windows.lock().set_busy("w2", true);
        assert_eq!(begin(&windows, "main"), Start::Busy);
        assert!(!windows.install_pending());
        windows.lock().set_busy("w2", false);
        assert_eq!(first(begin(&windows, "main")).0, "w2");
        // İşi olan pencere yok olunca bayrağı da gider.
        windows.lock().close_refused("w2");
        windows.lock().set_busy("w2", true);
        assert_eq!(close(&windows, &pending, "w2"), None);
        assert_eq!(first(begin(&windows, "main")).0, "main");
    }

    #[test]
    fn only_the_asked_window_with_the_current_id_may_begin_closing() {
        let (windows, _) = opened(1);
        let (label, id) = first(begin(&windows, "main"));
        assert!(windows.lock().is_asked(&label, id));
        assert!(!windows.lock().is_asked("main", id));
        windows.lock().ask_timed_out(&label, id);
        assert!(!windows.lock().is_asked(&label, id));
        // Yeni sıranın kimliği farklıdır: eski olay geçmez.
        let (again, next) = first(begin(&windows, "main"));
        assert!(windows.lock().is_asked(&again, next) && !windows.lock().is_asked(&again, id));
    }

    #[test]
    fn a_file_delivered_after_cleanup_drops_the_wait() {
        let (windows, pending) = opened(1);
        begin(&windows, "main");
        windows.lock().waiting.push("a.pdf".into());
        assert_eq!(close(&windows, &pending, "w2"), Some(Route::Notify("main".into())));
        assert!(!windows.install_pending());
    }

    #[test]
    fn silent_window_drops_the_wait_but_a_closing_one_does_not() {
        let (windows, _) = opened(0);
        let (label, id) = first(begin(&windows, "main"));
        windows.lock().ask_timed_out(&label, id + 1);
        assert!(windows.install_pending());
        windows.lock().ask_timed_out(&label, id);
        assert!(!windows.install_pending());
        // Kapanmaya başladı (kayıt sorusu ya da süren kayıt): süre işlemez.
        let (windows, pending) = opened(0);
        let (label, id) = first(begin(&windows, "main"));
        windows.lock().retire(&label, &pending);
        windows.lock().ask_timed_out(&label, id);
        assert!(windows.install_pending());
    }

    #[test]
    fn file_arriving_while_closing_and_last_window_closed_by_hand_do_not_install() {
        let (windows, pending) = opened(0);
        begin(&windows, "main");
        windows.lock().retire("main", &pending);
        windows.lock().enqueue("a.pdf".into(), &pending);
        assert_eq!(close(&windows, &pending, "main"), Some(Route::Replace));
        assert!(!windows.install_pending());
        let (windows, pending) = opened(0);
        begin(&windows, "main");
        windows.lock().close_refused("main");
        assert_eq!(close(&windows, &pending, "main"), None);
        assert!(!windows.defer_exit());
        assert_eq!(windows.lock().take_exit(), Some(false));
    }
}
