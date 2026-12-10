use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

static START: OnceLock<Instant> = OnceLock::new();

/// `main()` işlevinin ilk satırından çağrılır.
pub fn mark_start() {
    let _ = START.set(Instant::now());
}

fn ms_since_start() -> f64 {
    START.get().map_or(0.0, |s| s.elapsed().as_secs_f64() * 1000.0)
}

/// Yalnız `--perf-log` verildiğinde (`path` Some) bir şey yapar. Yol ya da içerik kaydı tutmaz.
pub struct Perf {
    path: Option<PathBuf>,
    window_ms: Mutex<Option<f64>>,
    open_ms: Mutex<Option<f64>>,
    done: AtomicBool,
}

impl Perf {
    pub fn new(path: Option<PathBuf>) -> Perf {
        Perf { path, window_ms: Mutex::new(None), open_ms: Mutex::new(None), done: AtomicBool::new(false) }
    }

    pub fn enabled(&self) -> bool {
        self.path.is_some()
    }

    pub fn window_loaded(&self) {
        if self.enabled() {
            self.window_ms.lock().unwrap().get_or_insert_with(ms_since_start);
        }
    }

    pub fn opened(&self, ms: f64) {
        if self.enabled() {
            self.open_ms.lock().unwrap().get_or_insert(ms);
        }
    }

    /// İlk çağrıda dosyayı yazar ve çıkış kodunu döner (0 başarı, 1 yazma hatası); çağıran uygulamayı kapatır.
    pub fn first_paint(&self) -> Option<i32> {
        let path = self.path.as_ref()?;
        if self.done.swap(true, Ordering::SeqCst) {
            return None;
        }
        let json = serde_json::json!({
            "start_to_first_paint_ms": ms_since_start(),
            "start_to_window_ms": *self.window_ms.lock().unwrap(),
            "open_ms": *self.open_ms.lock().unwrap(),
        });
        if std::fs::write(path, json.to_string()).is_err() {
            eprintln!("perf-log yazilamadi"); // yol yazılmaz
            return Some(1);
        }
        Some(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_failure_exits_with_code_1() {
        let bad = std::env::temp_dir().join("app-perf-no-such-dir").join("o.json");
        assert_eq!(Perf::new(Some(bad)).first_paint(), Some(1));
    }
    #[test]
    fn success_exits_0_once_and_disabled_does_nothing() {
        let ok = std::env::temp_dir().join("app-perf-ok.json");
        let p = Perf::new(Some(ok.clone()));
        assert_eq!(p.first_paint(), Some(0));
        assert_eq!(p.first_paint(), None);
        assert!(ok.exists());
        std::fs::remove_file(ok).unwrap();
        assert_eq!(Perf::new(None).first_paint(), None);
    }
}
