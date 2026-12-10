//! Kurtarma yazma yolu ölçümü.
//! `cargo test -p pdf-core --release --test perf_recovery -j 2 -- --ignored --nocapture`
use pdf_core::{DocWorker, DraftOp, Fill, FindQuery, Mark, MarkOp, PointPt, RecoveryOutcome};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "yadatas-perf-recovery-{}-{now}",
            std::process::id()
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn report_300(dir: &Path) -> DocWorker {
    let copies: Vec<_> = (0..3)
        .map(|i| {
            let copy = dir.join(format!("source-{i}.pdf"));
            std::fs::copy(fixture("report.pdf"), &copy).unwrap();
            copy
        })
        .collect();
    let source = DocWorker::spawn(copies[0].clone(), None).unwrap();
    for copy in &copies[1..] {
        source.add_source(copy.clone(), None).unwrap();
    }
    let path = dir.join("report-300.pdf");
    source.merge(vec![0, 1, 2], path.clone()).unwrap();
    drop(source);
    let worker = DocWorker::spawn(path, None).unwrap();
    let mut pages = worker.pages().unwrap();
    assert_eq!(pages.len(), 300);
    pages.remove(1);
    worker.apply(pages).unwrap();
    worker
}

fn add_notes(worker: &DocWorker, count: u32) {
    for index in 0..count {
        worker
            .apply_mark(
                index,
                MarkOp::Add(Mark::Note {
                    at: PointPt { x: 20., y: 20. },
                    text: "Ölçüm".into(),
                    created: String::new(),
                }),
            )
            .unwrap();
    }
}

fn redact_100() -> DocWorker {
    let worker = DocWorker::spawn(fixture("redact_100.pdf"), None).unwrap();
    assert_eq!(worker.pages().unwrap().len(), 100);
    let hits = worker
        .find(FindQuery::Text("Mehmet Demir".into()), 100)
        .unwrap()
        .hits;
    let first = hits.first().unwrap();
    worker
        .apply_draft(DraftOp::Add(
            first
                .rects
                .iter()
                .map(|&rect| (first.page, rect, Fill::White))
                .collect(),
        ))
        .unwrap();
    assert_eq!(worker.erase().unwrap().info.redacted, 1);
    worker
}

fn encrypted_100() -> DocWorker {
    let worker = DocWorker::spawn(fixture("encrypted.pdf"), Some("test123".into())).unwrap();
    let pages = worker.pages().unwrap();
    assert_eq!(pages.len(), 2);
    worker.apply(pages.repeat(50)).unwrap();
    worker
}

fn measure(worker: &DocWorker, dir: &Path, name: &str, expected_encrypted: bool) -> Duration {
    let mut longest_write = Duration::ZERO;
    for run in 1..=3 {
        worker.render(0, 1., 0).unwrap();
        let target = dir.join(format!("{name}-{run}.pdf"));
        let (finished, stop) = mpsc::channel();
        let (write_time, longest, samples) = thread::scope(|scope| {
            let (start, started) = mpsc::channel::<Instant>();
            let sampler = scope.spawn(move || {
                let interval = Duration::from_millis(50);
                let mut next = started.recv().unwrap() + interval;
                let mut requests = Vec::new();
                while let Err(mpsc::RecvTimeoutError::Timeout) =
                    stop.recv_timeout(next.saturating_duration_since(Instant::now()))
                {
                    requests.push(scope.spawn(move || {
                        let sent = Instant::now();
                        worker.render(0, 1., 0).unwrap();
                        sent.elapsed()
                    }));
                    next += interval;
                }
                let samples = requests.len();
                let longest = requests.into_iter().map(|r| r.join().unwrap()).max();
                (longest, samples)
            });
            let t = Instant::now();
            start.send(t).unwrap();
            let result = worker.write_recovery(target);
            let write_time = t.elapsed();
            finished.send(()).unwrap();
            let (longest, samples) = sampler.join().unwrap();
            assert!(
                matches!(result.unwrap(), RecoveryOutcome::Written { encrypted, .. }
                if encrypted == expected_encrypted)
            );
            (write_time, longest, samples)
        });
        let latency = longest
            .map(|d| format!("{:.3} ms", d.as_secs_f64() * 1000.))
            .unwrap_or_else(|| "örnek yok".into());
        println!(
            "{name} #{run}: yazma {:.3} ms, en uzun çizim {latency}, örnek {samples}",
            write_time.as_secs_f64() * 1000.
        );
        longest_write = longest_write.max(write_time);
    }
    longest_write
}

#[test]
#[ignore = "sürüm derlemesinde elle çalıştırılan ölçüm"]
fn recovery_write_worker_latency() {
    let dir = TempDir::new();
    let report = report_300(&dir.0);
    add_notes(&report, 3);
    let longest_write = measure(&report, &dir.0, "report-300", false);
    let redacted = redact_100();
    add_notes(&redacted, 50);
    measure(&redacted, &dir.0, "redact-100", false);
    measure(&encrypted_100(), &dir.0, "encrypted-100", true);
    // Boşta yazma zamanlaması çizim gecikmesi eşiğinin yerini aldı (K, 27 Kasım).
    assert!(
        longest_write < Duration::from_secs(1),
        "300 sayfalık belgenin yazımı bir saniye veya daha uzun sürdü: {longest_write:?}"
    );
}
