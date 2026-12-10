//! Yalnız testler için: geçici klasörler, testi çalıştıran iş parçacığı bitince (test geçse de kalsa da) silinir.
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

struct Cleanup(Vec<PathBuf>);
impl Drop for Cleanup {
    fn drop(&mut self) {
        for d in &self.0 {
            let _ = std::fs::remove_dir_all(d);
        }
    }
}
thread_local!(static DIRS: RefCell<Cleanup> = const { RefCell::new(Cleanup(Vec::new())) });
static N: AtomicU32 = AtomicU32::new(0);

/// Boş, var olmayan bir klasör yolu verir (oluşturmaz); iş parçacığı bitince silinir.
pub fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("app-{name}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&d);
    DIRS.with(|c| c.borrow_mut().0.push(d.clone()));
    d
}
