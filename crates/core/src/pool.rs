use crate::error::CoreError;
use crate::render::{rgb_to_rgba, RenderedPage};
use mupdf::{Colorspace, DisplayList, Matrix};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex, OnceLock};
use std::thread::JoinHandle;

/// Havuza yalnızca görüntü listesi gider; `Document` ve dosya tutamacı belge iş parçacığında kalır.
pub(crate) struct Job {
    pub list: DisplayList,
    pub ctm: Matrix,
    pub downscaled: bool,
    pub generation: u64,
    pub current: Arc<AtomicU64>,
    /// Belgenin yapışkan yazı tipi bayrağı; havuz iş parçacığında yüklenen eksik yazı tipi de buraya yazılır.
    pub substituted: Arc<AtomicBool>,
    pub reply: mpsc::Sender<Result<RenderedPage, CoreError>>,
}

struct Queue {
    jobs: VecDeque<Job>,
    shutdown: bool,
}

pub struct RenderPool {
    shared: Arc<(Mutex<Queue>, Condvar)>,
    threads: Vec<JoinHandle<()>>,
}

fn run(job: Job) {
    let Job { list, ctm, downscaled, generation, current, substituted, reply } = job;
    let result = if generation < current.load(Ordering::SeqCst) {
        Err(CoreError::Cancelled)
    } else {
        crate::fonts::take_missed();
        let r = list
            .to_pixmap(&ctm, &Colorspace::device_rgb(), false)
            .map_err(|_| CoreError::Internal("render failed".into()))
            .map(|pix| (pix.width(), pix.height(), rgb_to_rgba(&pix)));
        if crate::fonts::take_missed() {
            substituted.store(true, Ordering::SeqCst);
        }
        r.map(|(width, height, rgba)| RenderedPage { width, height, rgba, downscaled, font_substituted: substituted.load(Ordering::SeqCst) })
    };
    let _ = reply.send(result);
}

impl RenderPool {
    /// threads 0 ise 1.
    pub fn new(threads: usize) -> Arc<RenderPool> {
        let shared = Arc::new((Mutex::new(Queue { jobs: VecDeque::new(), shutdown: false }), Condvar::new()));
        let threads = (0..threads.max(1))
            .map(|_| {
                let shared = shared.clone();
                std::thread::spawn(move || loop {
                    let job = {
                        let (m, cv) = &*shared;
                        let mut q = m.lock().unwrap();
                        loop {
                            if let Some(j) = q.jobs.pop_front() {
                                break Some(j);
                            }
                            if q.shutdown {
                                break None;
                            }
                            q = cv.wait(q).unwrap();
                        }
                    };
                    match job {
                        Some(j) => {
                            // Panik yapan iş havuz iş parçacığını öldürmesin; bekleyen çağrı hata alır.
                            let reply = j.reply.clone();
                            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(j))).is_err() {
                                let _ = reply.send(Err(CoreError::Internal("render failed".into())));
                            }
                        }
                        None => return,
                    }
                })
            })
            .collect();
        Arc::new(RenderPool { shared, threads })
    }

    /// Uygulama genelinde tek havuz: available_parallelism / 2, en az 1, en çok 4.
    pub fn global() -> Arc<RenderPool> {
        static POOL: OnceLock<Arc<RenderPool>> = OnceLock::new();
        POOL.get_or_init(|| {
            let n = std::thread::available_parallelism().map_or(1, |n| n.get() / 2);
            RenderPool::new(n.clamp(1, 4))
        })
        .clone()
    }

    pub fn threads(&self) -> usize {
        self.threads.len()
    }

    pub(crate) fn submit(&self, job: Job) {
        let (m, cv) = &*self.shared;
        m.lock().unwrap().jobs.push_back(job);
        cv.notify_one();
    }
}

impl Drop for RenderPool {
    fn drop(&mut self) {
        let (m, cv) = &*self.shared;
        m.lock().unwrap().shutdown = true;
        cv.notify_all();
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pool_itself_rejects_stale_generation_jobs() {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/small.pdf");
        let doc = crate::Document::open(&path, None).unwrap();
        let (list, ctm, downscaled) = doc.display_list(0, 1.0, 0).unwrap();
        let pool = RenderPool::new(1);
        // Kuyruk kilidi tutulurken nesil değiştirilir: iş çalışmaya başlayamaz, zamanlama yarışı yok.
        let (lock, cv) = &*pool.shared;
        let mut queue = lock.lock().unwrap();
        let current = Arc::new(AtomicU64::new(1));
        let (reply, rx) = mpsc::channel();
        queue.jobs.push_back(Job { list, ctm, downscaled, generation: 1, current: current.clone(), substituted: Arc::new(AtomicBool::new(false)), reply });
        current.store(2, Ordering::SeqCst);
        cv.notify_one();
        drop(queue);
        assert!(matches!(rx.recv().unwrap(), Err(CoreError::Cancelled)));
        let (list, ctm, downscaled) = doc.display_list(1, 1.0, 0).unwrap();
        let (reply, rx) = mpsc::channel();
        pool.submit(Job { list, ctm, downscaled, generation: 2, current, substituted: Arc::new(AtomicBool::new(false)), reply });
        assert!(rx.recv().unwrap().is_ok());
    }
}
