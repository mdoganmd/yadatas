use crate::commands::open_with_history;
use crate::dto::StartupDto;
use crate::perf::Perf;
use crate::sessions::Sessions;
use crate::store::Store;
use crate::windows::Windows;
use pdf_core::RenderedPage;
use std::path::PathBuf;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Instant;
use tauri::{AppHandle, Manager};

/// `src/viewer/plan.ts` içindeki COARSE_FACTOR ile aynı olmalı (src/viewer/plan.test.ts denetler).
pub const COARSE_FACTOR: f32 = 0.25;
// Tek örnekli durum; DocInfoDto büyüdü, kutulamak yerine uyarı kapatıldı.
#[allow(clippy::large_enum_variant)]
enum State {
    Idle,
    Pending,
    Ready { doc_id: u32, info: Option<StartupDto>, pages: Vec<(f32, RenderedPage)> },
}

/// `src/viewer/layout.ts` `layoutPages` ile aynı: sayfa genişliği (zoom 1) aygıt pikseline yuvarlanır, ölçek bu genişliği tam verir.
fn snapped_scale(width_pt: f32, dpr: f32) -> f32 {
    if width_pt <= 0.0 {
        return (96.0 / 72.0) * dpr;
    }
    let w = f64::from(width_pt);
    ((w * 96.0 / 72.0 * f64::from(dpr)).round().max(1.0) / w) as f32
}

/// Başlangıç belgesini pencere yüklenirken açar ve 0. sayfayı önceden çizer.
pub struct Prefetch {
    state: Mutex<State>,
    ready: Condvar,
}

impl Prefetch {
    pub fn new() -> Prefetch {
        Prefetch { state: Mutex::new(State::Idle), ready: Condvar::new() }
    }

    pub fn start(app: &AppHandle, path: PathBuf, dpr: f32) {
        *app.state::<Prefetch>().lock() = State::Pending;
        let app = app.clone();
        std::thread::spawn(move || {
            let this = app.state::<Prefetch>();
            this.run_guarded(|| this.fill(&app.state::<Sessions>(), &app.state::<Store>(), &app.state::<Perf>(), &app.state::<Windows>(), path, dpr));
        });
    }

    /// Zehirli kilitten de kurtarır: bir çökme başlangıç açılışını kilitlememeli.
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `f` Ready'ye ulaşmadan çıkarsa (panik) durumu hataya çevirir ve bekleyenleri uyandırır.
    fn run_guarded(&self, f: impl FnOnce()) {
        struct Guard<'a>(&'a Prefetch);
        impl Drop for Guard<'_> {
            fn drop(&mut self) {
                let mut st = self.0.lock();
                if matches!(*st, State::Pending) {
                    *st = State::Ready { doc_id: 0, info: Some(StartupDto { path: String::new(), file_name: String::new(), doc: None, error: Some("internal") }), pages: Vec::new() };
                    self.0.ready.notify_all();
                }
            }
        }
        let _g = Guard(self);
        f();
    }

    fn fill(&self, sessions: &Sessions, store: &Store, perf: &Perf, windows: &Windows, path: PathBuf, dpr: f32) {
        let path = std::path::absolute(&path).unwrap_or(path);
        let file_name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let t = Instant::now();
        let path_text = path.to_string_lossy().into_owned();
        let next = match open_with_history(sessions, store, path, None, "main", |label| windows.is_open(label)) {
            Err(e) => State::Ready {
                doc_id: 0,
                info: Some(StartupDto { path: path_text, file_name, doc: None, error: Some(e.error.code) }),
                pages: Vec::new(),
            },
            Ok((id, worker, resume)) => {
                perf.opened(t.elapsed().as_secs_f64() * 1000.0);
                let doc = crate::udf_tab::doc_dto(sessions, id, &worker, &worker.info(), resume);
                let scale = snapped_scale(worker.info().pages.first().map_or(0.0, |p| p.width), dpr);
                let pages = [scale * COARSE_FACTOR, scale]
                    .into_iter()
                    .filter_map(|s| worker.render_screen(0, s, 0).ok().map(|p| (s, p)))
                    .collect();
                State::Ready { doc_id: id, info: Some(StartupDto { path: path_text, file_name, doc: Some(doc), error: None }), pages }
            }
        };
        *self.lock() = next;
        self.ready.notify_all();
    }

    /// Belge bilgisini bir kez verir; iş sürüyorsa bitmesini bekler.
    pub fn take_document(&self) -> Option<StartupDto> {
        let mut st = self.lock();
        while matches!(*st, State::Pending) {
            st = self.ready.wait(st).unwrap_or_else(|e| e.into_inner());
        }
        match &mut *st {
            State::Ready { info, .. } => info.take(),
            _ => None,
        }
    }

    pub(crate) fn discard_pages(&self, id: u32) {
        if let State::Ready { doc_id, pages, .. } = &mut *self.lock() {
            if *doc_id == id {
                pages.clear();
            }
        }
    }

    /// Engellemez; yalnızca eşleşen önceden çizilmiş 0. sayfayı bir kez verir.
    pub fn take_page(&self, doc_id: u32, index: u32, scale: f32) -> Option<RenderedPage> {
        let mut st = self.lock();
        match &mut *st {
            State::Ready { doc_id: d, pages, .. } if index == 0 && *d == doc_id => {
                let i = pages.iter().position(|(s, _)| (s - scale).abs() <= 1e-3)?;
                Some(pages.remove(i).1)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures").join(name)
    }
    fn filled(name: &str) -> Prefetch {
        let p = Prefetch::new();
        p.fill(&Sessions::new(), &store(), &Perf::new(None), &main_windows(), fixture(name), 1.0);
        p
    }
    fn main_windows() -> Windows {
        let windows = Windows::default();
        windows.lock().open("main");
        windows
    }

    fn store() -> Store {
        Store::load(crate::testtmp::dir("prefetch"))
    }

    #[test]
    fn prefetch_owner_is_main() {
        let p = Prefetch::new();
        let sessions = Sessions::new();
        let windows = Windows::default();
        windows.lock().open("main");
        p.fill(&sessions, &store(), &Perf::new(None), &windows, fixture("small.pdf"), 1.0);
        let id = p.take_document().unwrap().doc.unwrap().doc_id;
        assert_eq!(sessions.owner(id).as_deref(), Some("main"));
    }

    #[test]
    fn info_is_returned_once_with_file_name() {
        let p = filled("small.pdf");
        let r = p.take_document().unwrap();
        let info = r.doc.unwrap();
        assert_eq!((info.doc_id, info.file_name.as_str(), r.file_name.as_str()), (1, "small.pdf", "small.pdf"));
        assert!(p.take_document().is_none());
    }
    #[test]
    fn page_is_returned_once_and_only_for_matching_request() {
        let p = filled("small.pdf");
        let s = match &*p.lock() {
            State::Ready { pages, .. } => pages[1].0,
            _ => unreachable!(),
        };
        assert!(p.take_page(2, 0, s).is_none(), "wrong doc");
        assert!(p.take_page(1, 1, s).is_none(), "wrong index");
        assert!(p.take_page(1, 0, s * 1.01).is_none(), "wrong scale");
        assert!(p.take_page(1, 0, s + 0.0005).is_some());
        assert!(p.take_page(1, 0, s).is_none(), "already taken");
        assert!(p.take_page(1, 0, s * COARSE_FACTOR).is_some(), "coarse page");
    }
    #[test]
    fn snapped_scale_gives_whole_device_pixel_width() {
        for (w, dpr) in [(595.0f32, 1.0f32), (595.0, 1.25), (595.28, 1.5), (1191.0, 1.0)] {
            let px = f64::from(snapped_scale(w, dpr)) * f64::from(w);
            assert!((px - px.round()).abs() < 1e-3, "{w} {dpr} {px}");
        }
        assert_eq!(snapped_scale(0.0, 1.0), 96.0 / 72.0);
    }
    #[test]
    fn idle_returns_none_without_blocking() {
        let p = Prefetch::new();
        assert!(p.take_document().is_none());
        assert!(p.take_page(1, 0, 1.0).is_none());
    }
    #[test]
    fn corrupt_file_gives_error() {
        assert_eq!(filled("corrupt.pdf").take_document().unwrap().error, Some("corrupt"));
    }
    #[test]
    fn startup_error_keeps_path_and_name_for_retry() {
        let r = filled("encrypted.pdf").take_document().unwrap();
        assert_eq!(r.error, Some("needs_password"));
        assert!(r.doc.is_none());
        assert_eq!(r.file_name, "encrypted.pdf");
        assert!(r.path.ends_with("encrypted.pdf"));
    }
    #[test]
    fn coarse_factor_matches_plan_ts() {
        assert_eq!(COARSE_FACTOR, 0.25);
    }
    #[test]
    fn panic_on_prefetch_thread_yields_internal_error_not_a_hang() {
        let p = std::sync::Arc::new(Prefetch::new());
        *p.lock() = State::Pending;
        let q = p.clone();
        let _ = std::thread::spawn(move || q.run_guarded(|| panic!("boom"))).join();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(p.take_document().map(|r| r.error)).unwrap());
        let got = rx.recv_timeout(std::time::Duration::from_secs(5)).expect("take_document hung");
        assert_eq!(got, Some(Some("internal")));
    }
    #[test]
    fn take_document_waits_for_pending() {
        let p = std::sync::Arc::new(Prefetch::new());
        *p.lock() = State::Pending;
        let q = p.clone();
        let h = std::thread::spawn(move || q.take_document().unwrap().doc.is_some());
        std::thread::sleep(std::time::Duration::from_millis(50));
        p.fill(&Sessions::new(), &store(), &Perf::new(None), &main_windows(), fixture("small.pdf"), 1.0);
        assert!(h.join().unwrap());
    }
}
