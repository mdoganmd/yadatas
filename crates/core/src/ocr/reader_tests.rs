//! Okuyucu: sahte motorlar ve kanallar; en sonda gerçek motorlarla bir tur.

use super::job_tests::{fixture, fixture_pages, SCAN, TEXT};
use super::{
    system_engines, tesseract_backend, windows_backend, OcrBackend, OcrLang, OcrLine, OcrPage, OcrWord, ReadConfig,
    ReadEngine, ReadEngines, ReadState, ReadStatus, Reader,
};
use crate::{CoreError, DocWorker, PageRef};
use mupdf::{pdf::PdfDocument, Buffer, Colorspace, Matrix};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const LONG: Duration = Duration::from_secs(30);
const ON: ReadConfig = ReadConfig { enabled: true, lang: OcrLang::Tr };

type Started = (ReadEngine, OcrLang);

/// Sahte motorun tanıma çağrısı: `started` ile haber verir, `go` yanıtını bekler.
struct Fake {
    who: Started,
    started: Sender<Started>,
    go: Arc<Mutex<Receiver<Result<bool, CoreError>>>>,
    cancellable: bool,
    finished: Arc<AtomicU32>,
    /// Yaşayan motorları saymak için.
    _engine: Arc<()>,
}

impl OcrBackend for Fake {
    fn recognize(&self, _: &[u8], _: u32, _: u32, cancel: &AtomicBool) -> Result<OcrPage, CoreError> {
        let result = self.answer(cancel);
        self.finished.fetch_add(1, Ordering::SeqCst);
        result
    }

    fn max_dimension(&self) -> u32 {
        300
    }
}

impl Fake {
    fn answer(&self, cancel: &AtomicBool) -> Result<OcrPage, CoreError> {
        let go = self.go.lock().unwrap();
        self.started.send(self.who).unwrap();
        let deadline = Instant::now() + LONG;
        loop {
            match go.recv_timeout(Duration::from_millis(5)) {
                Ok(Ok(words)) => {
                    let line = OcrLine { words: vec![OcrWord { text: "okundu".into(), rect: [20., 100., 120., 116.] }] };
                    return Ok(OcrPage { lines: if words { vec![line] } else { vec![] }, text_angle: None });
                }
                // Panik denemesi.
                Ok(Err(CoreError::NotFound)) => panic!("sahte motor"),
                Ok(Err(error)) => return Err(error),
                Err(RecvTimeoutError::Timeout) if Instant::now() < deadline => {
                    if self.cancellable && cancel.load(Ordering::Relaxed) {
                        return Err(CoreError::Cancelled);
                    }
                }
                Err(_) => return Err(CoreError::Cancelled),
            }
        }
    }
}

struct Rig {
    worker: Arc<DocWorker>,
    reader: Reader,
    started: Receiver<Started>,
    go: Sender<Result<bool, CoreError>>,
    finished: Arc<AtomicU32>,
    engines: Arc<()>,
    events: Receiver<ReadStatus>,
    path: PathBuf,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.worker.close_ocr();
        let _ = std::fs::remove_file(&self.path);
    }
}

fn save(bytes: &[u8]) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("yadatas-reader-{}-{id}.pdf", std::process::id()));
    std::fs::write(&path, bytes).unwrap();
    path
}

fn rig_with(bytes: &[u8], windows: bool, cancellable: bool) -> Rig {
    let path = save(bytes);
    let worker = Arc::new(DocWorker::spawn(path.clone(), None).unwrap());
    let (started_tx, started) = channel();
    let (go, go_rx) = channel();
    let go_rx = Arc::new(Mutex::new(go_rx));
    let (finished, alive) = (Arc::new(AtomicU32::new(0)), Arc::new(()));
    let (done, engine) = (finished.clone(), alive.clone());
    let engines: ReadEngines = Box::new(move |kind, lang| {
        if kind == ReadEngine::Windows && !windows {
            return Err(CoreError::OcrUnavailable);
        }
        Ok(Box::new(Fake { who: (kind, lang), started: started_tx.clone(), go: go_rx.clone(), cancellable, finished: done.clone(), _engine: engine.clone() }))
    });
    let (events_tx, events) = channel();
    let reader = worker.start_reader(ON, false, engines, move |status| {
        let _ = events_tx.send(status);
    });
    Rig { worker, reader, started, go, finished, engines: alive, events, path }
}

fn rig(pages: usize) -> Rig {
    rig_with(&fixture(SCAN, pages), true, true)
}

impl Rig {
    fn started(&self) -> Started {
        self.started.recv_timeout(LONG).expect("tanıma başlamadı")
    }

    fn idle(&self) {
        assert_eq!(self.started.recv_timeout(Duration::from_millis(700)), Err(RecvTimeoutError::Timeout));
    }

    fn ok(&self) {
        self.go.send(Ok(true)).unwrap();
    }

    fn fail(&self) {
        self.go.send(Err(CoreError::Internal("x".into()))).unwrap();
    }

    fn read_pages(&self) -> Vec<usize> {
        (0..self.worker.info().page_count)
            .filter(|&i| self.worker.page_text_with(i, true).unwrap() != self.worker.page_text(i).unwrap())
            .map(|i| i as usize)
            .collect()
    }

    /// `state` gelene kadar olaylar; anahtarlar biriktirilir.
    fn until(&self, state: ReadState) -> (ReadStatus, Vec<String>) {
        let mut keys = Vec::new();
        loop {
            let status = self.events.recv_timeout(LONG).expect("olay gelmedi");
            keys.extend(status.keys.clone());
            if status.state == state {
                return (status, keys);
            }
        }
    }
}

#[test]
fn visible_page_first_then_the_nearest_unread() {
    let rig = rig(5);
    rig.reader.focus(Some(2));
    let mut order = Vec::new();
    let mut before = Vec::new();
    for step in 0..5 {
        assert_eq!(rig.started(), (ReadEngine::Windows, OcrLang::Tr));
        if step > 0 {
            let now = rig.read_pages();
            order.extend(now.iter().filter(|i| !before.contains(*i)).copied());
            before = now;
        }
        rig.ok();
    }
    let (status, mut keys) = rig.until(ReadState::Done);
    order.extend(rig.read_pages().into_iter().filter(|i| !before.contains(i)));
    assert_eq!(order, [2, 3, 1, 4, 0]);
    assert_eq!((status.done, status.total), (5, 5));
    keys.sort();
    let mut all = rig.worker.info().keys;
    all.sort();
    assert_eq!(keys, all);
}

#[test]
fn focus_moves_during_reading() {
    let rig = rig(5);
    rig.reader.focus(Some(0));
    rig.started();
    rig.reader.focus(Some(4));
    rig.ok();
    rig.started();
    assert_eq!(rig.read_pages(), [0]);
    rig.ok();
    rig.started();
    assert_eq!(rig.read_pages(), [0, 4]);
}

#[test]
fn text_pages_are_classified_without_recognition() {
    let rig = rig_with(&fixture(TEXT, 40), true, true);
    rig.reader.focus(Some(0));
    let (status, keys) = rig.until(ReadState::Done);
    assert_eq!((status.done, status.total, keys), (40, 40, vec![]));
    rig.idle();

    let rig = rig_with(&fixture_pages(&[TEXT, SCAN]), true, true);
    rig.reader.focus(Some(0));
    rig.started();
    rig.ok();
    let (status, keys) = rig.until(ReadState::Done);
    assert_eq!((status.done, status.total), (2, 2));
    assert_eq!(keys, [rig.worker.info().keys[1].clone()]);
    // Yeniden odaklanınca durum bir kez hemen gelir.
    rig.reader.focus(None);
    rig.reader.focus(Some(0));
    let status = rig.events.recv_timeout(LONG).unwrap();
    assert_eq!((status.done, status.total, status.state, status.keys), (2, 2, ReadState::Done, vec![]));
}

#[test]
fn an_edit_during_reading_drops_the_late_result_and_reads_again() {
    let rig = rig(1);
    rig.reader.focus(Some(0));
    rig.started();
    rig.worker.reload().unwrap();
    rig.ok();
    rig.started();
    assert_eq!(rig.read_pages(), Vec::<usize>::new());
    rig.ok();
    rig.until(ReadState::Done);
    assert_eq!(rig.read_pages(), [0]);
    // Boştayken yapılan döndürme de yeniden okunur.
    let page = rig.worker.pages().unwrap()[0];
    rig.worker.apply(vec![PageRef { rotation: 90, ..page }]).unwrap();
    rig.started();
    rig.ok();
}

#[test]
fn closing_does_not_wait_for_a_slow_engine() {
    let mut rig = rig_with(&fixture(SCAN, 2), true, false);
    rig.reader.focus(Some(0));
    rig.started();
    let path = rig.path.clone();
    let spare = Arc::new(DocWorker::spawn(save(&fixture(SCAN, 1)), None).unwrap());
    let worker = std::mem::replace(&mut rig.worker, spare);
    worker.close_ocr();
    drop(worker);
    // Kapatma motoru beklemedi: tanıma hâlâ sürüyor.
    assert_eq!(rig.finished.load(Ordering::SeqCst), 0);
    std::fs::remove_file(&path).unwrap();
    assert!(rig.reader.is_closed());
    rig.ok();
    // Okuyucu biter: olay kanalının gönderen ucu düşer. İstenen kapatma "durdu" göndermez.
    while let Ok(status) = rig.events.recv_timeout(LONG) {
        assert_ne!(status.state, ReadState::Stopped);
    }
    let _ = std::fs::remove_file(rig.worker.path());
}

#[test]
fn three_errors_in_a_row_move_to_tesseract_and_three_more_stop() {
    let rig = rig(5);
    rig.reader.focus(Some(0));
    for _ in 0..3 {
        assert_eq!(rig.started().0, ReadEngine::Windows);
        rig.fail();
    }
    for _ in 0..3 {
        assert_eq!(rig.started().0, ReadEngine::Tesseract);
        rig.fail();
    }
    let (status, keys) = rig.until(ReadState::Stopped);
    assert_eq!((status.done, status.total, keys), (0, 5, vec![]));
    rig.reader.focus(None);
    rig.reader.focus(Some(0));
    rig.idle();
}

#[test]
fn a_page_the_engine_failed_on_is_not_tried_again_after_refocus() {
    let rig = rig(3);
    rig.reader.focus(Some(0));
    rig.started();
    rig.fail();
    for _ in 0..2 {
        rig.started();
        // Boş sayfa hata değildir.
        rig.go.send(Ok(false)).unwrap();
    }
    let (status, _) = rig.until(ReadState::Done);
    assert_eq!((status.done, status.total), (2, 3));
    rig.reader.focus(None);
    rig.reader.focus(Some(0));
    rig.idle();
    // Dil değişimi yeniden dener.
    rig.reader.configure(ReadConfig { lang: OcrLang::En, ..ON });
    rig.started();
}

#[test]
fn deleting_the_failed_page_reports_the_new_total() {
    let rig = rig(3);
    rig.reader.focus(Some(0));
    rig.started();
    rig.fail();
    for _ in 0..2 {
        rig.started();
        rig.ok();
    }
    let (status, _) = rig.until(ReadState::Done);
    assert_eq!((status.done, status.total), (2, 3));
    let pages = rig.worker.pages().unwrap();
    rig.worker.apply(pages[1..].to_vec()).unwrap();
    let (status, _) = rig.until(ReadState::Done);
    assert_eq!((status.done, status.total), (2, 2));
}

#[test]
fn cancelled_without_the_flag_is_a_failed_page() {
    let rig = rig(2);
    rig.reader.focus(Some(0));
    rig.started();
    rig.go.send(Err(CoreError::Cancelled)).unwrap();
    rig.started();
    rig.ok();
    let (status, _) = rig.until(ReadState::Done);
    assert_eq!((status.done, status.total), (1, 2));
    rig.idle();
}

#[test]
fn a_panicking_engine_closes_the_reader() {
    let rig = rig(1);
    rig.reader.focus(Some(0));
    rig.started();
    rig.go.send(Err(CoreError::NotFound)).unwrap();
    let thread = rig.reader.thread();
    let deadline = Instant::now() + LONG;
    while thread.strong_count() > 0 {
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    assert!(rig.reader.is_closed());
    let states: Vec<_> = rig.events.try_iter().map(|status| status.state).collect();
    assert_eq!(states.last(), Some(&ReadState::Stopped), "{states:?}");
}

#[test]
fn pause_cancels_the_page_and_resume_reads_it_again() {
    let rig = rig(2);
    rig.reader.focus(Some(0));
    rig.started();
    rig.reader.set_paused(true);
    rig.idle();
    rig.reader.set_paused(false);
    rig.started();
    assert_eq!(rig.read_pages(), Vec::<usize>::new());
    rig.ok();
    rig.started();
    assert_eq!(rig.read_pages(), [0]);
    // Etkin olmayan belge okunmaz ve uyuyan okuyucu motor tutmaz.
    assert!(Arc::strong_count(&rig.engines) > 2);
    rig.reader.focus(None);
    rig.idle();
    // Kalanlar: düzenek ve motor kurucusu.
    assert_eq!(Arc::strong_count(&rig.engines), 2);
    assert_eq!(rig.read_pages(), [0]);
}

#[test]
fn switching_off_or_changing_language_drops_the_text() {
    let rig = rig(1);
    rig.reader.focus(Some(0));
    rig.started();
    rig.ok();
    rig.until(ReadState::Done);
    rig.reader.configure(ReadConfig { lang: OcrLang::En, ..ON });
    assert_eq!(rig.started(), (ReadEngine::Windows, OcrLang::En));
    assert_eq!(rig.read_pages(), Vec::<usize>::new());
    rig.ok();
    rig.until(ReadState::Done);
    rig.reader.configure(ReadConfig { enabled: false, lang: OcrLang::En });
    let deadline = Instant::now() + LONG;
    while !rig.read_pages().is_empty() {
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    rig.idle();
}

#[test]
fn without_the_windows_package_tesseract_reads() {
    let rig = rig_with(&fixture(SCAN, 1), false, true);
    rig.reader.focus(Some(0));
    assert_eq!(rig.started().0, ReadEngine::Tesseract);
    rig.ok();
}

/// Sıradaki olay silme olayı olmalı; dönen: (anahtar sayısı, toplam, durum).
fn cleared(rig: &Rig) -> (usize, u32, ReadState) {
    let status = rig.events.recv_timeout(LONG).expect("olay gelmedi");
    assert!(status.cleared, "{status:?}");
    let mut keys = status.keys;
    keys.sort();
    let mut all = rig.worker.info().keys;
    all.sort();
    assert!(keys.iter().all(|key| all.contains(key)));
    assert_eq!(status.done, 0);
    (keys.len(), status.total, status.state)
}

fn read_all(rig: &Rig, pages: usize) {
    rig.reader.focus(Some(0));
    for _ in 0..pages {
        rig.started();
        rig.ok();
    }
    rig.until(ReadState::Done);
}

#[test]
fn a_language_change_names_the_cleared_pages_before_any_new_one() {
    let rig = rig(2);
    read_all(&rig, 2);
    rig.reader.configure(ReadConfig { lang: OcrLang::En, ..ON });
    assert_eq!(cleared(&rig), (2, 2, ReadState::Reading));
    rig.started();
    rig.ok();
    rig.started();
    rig.ok();
    let mut keys = Vec::new();
    loop {
        let status = rig.events.recv_timeout(LONG).unwrap();
        assert!(!status.cleared);
        keys.extend(status.keys);
        if status.state == ReadState::Done {
            break;
        }
    }
    assert_eq!(keys.len(), 2);
}

#[test]
fn switching_off_names_the_cleared_pages_even_when_unfocused() {
    for focused in [true, false] {
        let rig = rig(2);
        read_all(&rig, 2);
        if !focused {
            rig.reader.focus(None);
        }
        rig.reader.configure(ReadConfig { enabled: false, ..ON });
        assert_eq!(cleared(&rig), (2, 2, ReadState::Done));
        assert!(rig.events.recv_timeout(Duration::from_millis(700)).is_err());
    }
}

#[test]
fn nothing_stored_sends_no_cleared_event_and_a_blank_page_is_not_named() {
    let rig = rig(2);
    rig.reader.focus(None);
    rig.reader.configure(ReadConfig { lang: OcrLang::En, ..ON });
    assert!(rig.events.recv_timeout(Duration::from_millis(700)).is_err());
    rig.reader.focus(Some(0));
    rig.started();
    rig.go.send(Ok(false)).unwrap();
    rig.started();
    rig.go.send(Ok(false)).unwrap();
    let (status, keys) = rig.until(ReadState::Done);
    assert_eq!((status.done, status.total, keys), (2, 2, vec![]));
    rig.reader.focus(None);
    rig.reader.configure(ON);
    assert!(rig.events.recv_timeout(Duration::from_millis(700)).is_err());
}

#[test]
fn a_blank_page_beside_a_read_one_counts_but_only_the_read_one_is_named() {
    let rig = rig(2);
    rig.reader.focus(Some(0));
    rig.started();
    rig.go.send(Ok(false)).unwrap();
    rig.started();
    rig.ok();
    let (status, keys) = rig.until(ReadState::Done);
    assert_eq!((status.done, status.total), (2, 2));
    assert_eq!(keys, [rig.worker.info().keys[1].clone()]);
    rig.reader.configure(ReadConfig { enabled: false, ..ON });
    assert_eq!(cleared(&rig), (1, 2, ReadState::Done));
}

#[test]
fn text_of_a_deleted_page_still_sends_the_cleared_event() {
    let rig = rig(2);
    rig.reader.focus(Some(0));
    rig.started();
    rig.ok();
    rig.started();
    rig.go.send(Ok(false)).unwrap();
    rig.until(ReadState::Done);
    // Metinli 0. sayfa silinir: depoda yalnız geri almanın isteyeceği metin kalır.
    let kept = rig.worker.pages().unwrap()[1];
    rig.worker.apply(vec![kept]).unwrap();
    rig.reader.configure(ReadConfig { enabled: false, ..ON });
    loop {
        let status = rig.events.recv_timeout(LONG).expect("silme olayı gelmedi");
        if status.cleared {
            assert_eq!((status.keys, status.total), (vec![], 1));
            break;
        }
    }
}

/// Metnin resmini tek sayfaya koyan uydurma tarama.
fn scanned_text(line: &str) -> Vec<u8> {
    let stream = format!("BT /F 13 Tf 10 150 Td ({line}) Tj ET\n");
    let source = PdfDocument::from_bytes(&fixture(&stream, 1)).unwrap();
    let pixels = source
        .load_pdf_page(0)
        .unwrap()
        .to_pixmap(&Matrix::new_scale(4., 4.), &Colorspace::device_gray(), false, false)
        .unwrap();
    let mut doc = PdfDocument::new();
    let image = doc.add_image(&mupdf::Image::from_pixmap(&pixels).unwrap()).unwrap();
    let mut page = doc.new_page((200., 300.)).unwrap().object();
    let mut images = doc.new_dict().unwrap();
    images.dict_put("I", image).unwrap();
    let mut resources = doc.new_dict().unwrap();
    resources.dict_put("XObject", images).unwrap();
    page.dict_put("Resources", resources).unwrap();
    let content = Buffer::from_bytes(b"q 200 0 0 300 0 0 cm /I Do Q").unwrap();
    page.dict_put("Contents", doc.add_stream(&content, None, false).unwrap()).unwrap();
    let mut bytes = Vec::new();
    doc.write_to(&mut bytes).unwrap();
    bytes
}

#[test]
fn real_engines_read_a_synthetic_scan_in_the_background() {
    let windows_only: ReadEngines = Box::new(|engine, lang| match engine {
        ReadEngine::Windows => windows_backend(lang),
        ReadEngine::Tesseract => Err(CoreError::OcrUnavailable),
    });
    let tesseract_only: ReadEngines = Box::new(|engine, lang| match engine {
        ReadEngine::Windows => Err(CoreError::OcrUnavailable),
        ReadEngine::Tesseract => tesseract_backend(lang),
    });
    let mut runs = vec![("Tesseract", tesseract_only), ("seçilen", system_engines())];
    match windows_backend(OcrLang::Tr) {
        Ok(_) => runs.push(("Windows", windows_only)),
        Err(_) => eprintln!("SKIPPED: Windows Türkçe OCR paketi yok"),
    }
    for (name, engines) in runs {
        let path = save(&scanned_text("Sentetik tarama metni 2026"));
        let worker = Arc::new(DocWorker::spawn(path.clone(), None).unwrap());
        let (tx, events) = channel();
        let reader = worker.start_reader(ON, false, engines, move |status| {
            let _ = tx.send(status);
        });
        let begun = Instant::now();
        reader.focus(Some(0));
        while events.recv_timeout(LONG).expect("olay gelmedi").state != ReadState::Done {}
        let read: String = worker.page_text_with(0, true).unwrap().iter().flat_map(|l| &l.chars).map(|c| c.c).collect();
        println!("{name}: {:?} {read:?}", begun.elapsed());
        assert!(read.contains("Sentetik") && read.contains("2026"), "{name}: {read}");
        worker.close_ocr();
        drop(worker);
        std::fs::remove_file(path).unwrap();
    }
}
