use crate::{dto::ErrorDto, sessions::Sessions, store::{Lang, Settings, Store}};
use pdf_core::ocr::{system_engines, tesseract_backend, windows_backend, OcrBackend, OcrLang, ReadConfig, ReadState, ReadStatus, Reader};
use pdf_core::{CoreError, DocWorker};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::{atomic::AtomicBool, Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, EventTarget, Manager, WebviewWindow};

pub(crate) fn worker(
    app: &AppHandle,
    window: &str,
    session: u32,
) -> Result<Arc<DocWorker>, ErrorDto> {
    let sessions = app.state::<Sessions>();
    if sessions.owner(session).as_deref() != Some(window) {
        return Err(ErrorDto::code("unknown_document"));
    }
    sessions.get(session)
}

/// Kalıcı tanımanın, toplu OCR'ın ve Word/metin çıktısının motoru; iş başında bir kez seçilir.
pub(crate) fn job_backend(lang: Lang, cancel: &AtomicBool) -> Result<Box<dyn OcrBackend>, CoreError> {
    select_backend(lang, cancel, tesseract_backend, windows_backend)
}

type Engine = Result<Box<dyn OcrBackend>, CoreError>;

fn ocr_lang(lang: Lang) -> OcrLang {
    match lang {
        Lang::Tr => OcrLang::Tr,
        Lang::En => OcrLang::En,
    }
}

pub(crate) fn read_config(settings: &Settings) -> ReadConfig {
    ReadConfig { enabled: settings.ocr_background, lang: ocr_lang(settings.ocr_lang) }
}

fn select_backend(
    lang: Lang,
    cancel: &AtomicBool,
    tesseract: impl FnOnce(OcrLang) -> Engine,
    windows: impl Fn(OcrLang) -> Engine,
) -> Engine {
    let chosen = ocr_lang(lang);
    if let Ok(backend) = tesseract(chosen) {
        // Motor ancak tanırken kurulur: kurulamayacağı küçük boş bir resimle sayfalardan önce anlaşılır.
        match backend.recognize(&[255; 32 * 32 * 4], 32, 32, cancel) {
            // İptal motor hatası değildir; iş iptali kendisi görür.
            Ok(_) | Err(CoreError::Cancelled) => return Ok(backend),
            Err(_) => {}
        }
    }
    // Öteki dile sessizce geçilmez.
    windows(chosen).map_err(|_| CoreError::OcrUnavailable)
}

/// Arka plan okuyucuları: belge başına bir tane, pencerede yalnız etkin belge okunur.
#[derive(Clone, Default)]
pub(crate) struct Readers(Arc<Mutex<ReaderBook>>);

#[derive(Default)]
struct ReaderBook {
    docs: HashMap<u32, Reader>,
    focused: HashMap<String, u32>,
    pauses: u32,
    /// Kapanmış okuyucularınki de: çıkış onları bekler.
    threads: Vec<Weak<()>>,
}

impl Readers {
    fn lock(&self) -> MutexGuard<'_, ReaderBook> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `doc`: (belge, görünen sayfa). `start` okuyucu yoksa kurar; değeri baştan duraklatılıp duraklatılmadığıdır.
    fn focus(&self, window: &str, doc: Option<(u32, u32)>, start: impl FnOnce(bool) -> Reader) {
        let mut book = self.lock();
        // Kapanan belgelerin ve değişen UDF işçilerinin okuyucuları düşer.
        book.docs.retain(|_, reader| !reader.is_closed());
        let previous = match doc {
            Some((id, _)) => book.focused.insert(window.to_owned(), id),
            None => book.focused.remove(window),
        };
        if let Some(reader) = previous.filter(|&id| doc.is_none_or(|(now, _)| now != id)).and_then(|id| book.docs.get(&id)) {
            reader.focus(None);
        }
        let Some((id, index)) = doc else { return };
        let paused = book.pauses > 0;
        if !book.docs.contains_key(&id) {
            let reader = start(paused);
            book.threads.retain(|thread| thread.strong_count() > 0);
            book.threads.push(reader.thread());
            book.docs.insert(id, reader);
        }
        book.docs[&id].focus(Some(index));
    }

    /// Çıkış ve kurulum öncesi: okuyucular kapanır, iş parçacıklarının bitmesi en çok `limit` beklenir. `false`: süre doldu.
    pub(crate) fn close_all(&self, limit: Duration) -> bool {
        let threads = {
            let mut book = self.lock();
            book.docs.clear();
            book.focused.clear();
            book.threads.clone()
        };
        let deadline = Instant::now() + limit;
        while threads.iter().any(|thread| thread.strong_count() > 0) {
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        true
    }

    pub(crate) fn configure(&self, config: ReadConfig) {
        for reader in self.lock().docs.values() {
            reader.configure(config);
        }
    }

    /// Kalıcı OCR, toplu OCR ve OCR'lı çıktı sürerken okuyucular bekler; dönen değer düşünce sürerler.
    pub(crate) fn pause(&self) -> ReadersPause {
        let mut book = self.lock();
        book.pauses += 1;
        for reader in book.docs.values() {
            reader.set_paused(true);
        }
        ReadersPause(self.clone())
    }
}

pub(crate) struct ReadersPause(Readers);

impl Drop for ReadersPause {
    fn drop(&mut self) {
        let mut book = self.0.lock();
        book.pauses -= 1;
        if book.pauses == 0 {
            for reader in book.docs.values() {
                reader.set_paused(false);
            }
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct OcrTextDto {
    doc_id: u32,
    keys: Vec<String>,
    done: u32,
    total: u32,
    state: &'static str,
    cleared: bool,
}

impl OcrTextDto {
    fn new(doc_id: u32, status: ReadStatus) -> Self {
        let state = match status.state {
            ReadState::Reading => "reading",
            ReadState::Done => "done",
            ReadState::Stopped => "stopped",
        };
        Self { doc_id, keys: status.keys, done: status.done, total: status.total, state, cleared: status.cleared }
    }
}

/// Her pencere etkin belgesi ya da görünen sayfası değişince çağırır.
#[tauri::command]
pub(crate) fn reading_focus(app: AppHandle, window: WebviewWindow, doc_id: Option<u32>, index: u32) -> Result<(), ErrorDto> {
    let label = window.label();
    let found = doc_id.map(|id| worker(&app, label, id).map(|worker| (id, worker))).transpose();
    // Bilinmeyen belgede de pencerenin önceki belgesi bırakılır.
    let doc = found.as_ref().ok().and_then(Option::as_ref);
    app.state::<Readers>().focus(label, doc.map(|(id, _)| (*id, index)), |paused| {
        let (id, worker) = doc.expect("odaklanan belge");
        let (id, app_handle, target) = (*id, app.clone(), label.to_owned());
        let config = read_config(&app.state::<Store>().settings());
        worker.start_reader(config, paused, system_engines(), move |status| {
            let _ = app_handle.emit_to(EventTarget::webview_window(&target), "ocr-text", OcrTextDto::new(id, status));
        })
    });
    found.map(|_| ())
}

#[tauri::command]
pub(crate) async fn has_scanned_pages(
    app: AppHandle,
    window: WebviewWindow,
    session: u32,
) -> Result<bool, ErrorDto> {
    let worker = worker(&app, window.label(), session)?;
    tauri::async_runtime::spawn_blocking(move || worker.has_scanned_pages().map_err(Into::into))
        .await
        .map_err(|_| ErrorDto::code("internal"))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use pdf_core::ocr::OcrPage;
    use std::cell::RefCell;

    /// `max_dimension` hangi motorun seçildiğini söyler.
    struct Fake(u32, Result<(), CoreError>);
    impl OcrBackend for Fake {
        fn recognize(&self, _: &[u8], _: u32, _: u32, _: &AtomicBool) -> Result<OcrPage, CoreError> {
            self.1.clone().map(|()| OcrPage { lines: Vec::new(), text_angle: None })
        }
        fn max_dimension(&self) -> u32 { self.0 }
    }

    const TESSERACT: u32 = 1;

    /// Seçilen motor ve denenen Windows dilleri; `tesseract`: `None` = arka uç yok.
    fn pick(lang: Lang, tesseract: Option<Result<(), CoreError>>, installed: &[OcrLang]) -> (Result<u32, CoreError>, Vec<OcrLang>) {
        let asked = RefCell::new(Vec::new());
        let got = select_backend(
            lang,
            &AtomicBool::new(false),
            |_| tesseract.map(|trial| Box::new(Fake(TESSERACT, trial)) as Box<dyn OcrBackend>).ok_or(CoreError::OcrUnavailable),
            |l| {
                asked.borrow_mut().push(l);
                if !installed.contains(&l) {
                    return Err(CoreError::OcrUnavailable);
                }
                Ok(Box::new(Fake(if l == OcrLang::Tr { 2 } else { 3 }, Ok(()))) as Box<dyn OcrBackend>)
            },
        );
        (got.map(|backend| backend.max_dimension()), asked.into_inner())
    }

    #[test]
    fn tesseract_then_windows_in_the_chosen_language_only() {
        use OcrLang::{En, Tr};
        let broken = || Some(Err(CoreError::Internal("x".into())));
        assert_eq!(pick(Lang::Tr, Some(Ok(())), &[Tr, En]), (Ok(TESSERACT), vec![]));
        assert_eq!(pick(Lang::Tr, Some(Err(CoreError::Cancelled)), &[Tr]), (Ok(TESSERACT), vec![]));
        assert_eq!(pick(Lang::En, broken(), &[Tr, En]), (Ok(3), vec![En]));
        assert_eq!(pick(Lang::En, None, &[Tr]), (Err(CoreError::OcrUnavailable), vec![En]));
        assert_eq!(pick(Lang::Tr, broken(), &[En]), (Err(CoreError::OcrUnavailable), vec![Tr]));
        assert_eq!(pick(Lang::Tr, None, &[]), (Err(CoreError::OcrUnavailable), vec![Tr]));
    }

    use pdf_core::ocr::{ReadEngines, ReadState};
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};

    /// Tanımaya başladığını haber verir, iptale kadar bekler.
    struct Slow(Sender<u32>, u32);
    impl OcrBackend for Slow {
        fn recognize(&self, _: &[u8], _: u32, _: u32, cancel: &AtomicBool) -> Result<OcrPage, CoreError> {
            let _ = self.0.send(self.1);
            while !cancel.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(CoreError::Cancelled)
        }
        fn max_dimension(&self) -> u32 { 100 }
    }

    fn scan_worker() -> Arc<DocWorker> {
        // Tek sayfalık uydurma tarama: sayfayı kaplayan 1 piksellik görsel.
        let stream = "q 200 0 0 300 0 0 cm BI /W 1 /H 1 /BPC 8 /CS /G /F /AHx ID FF> EI Q\n";
        let pdf = format!(concat!(
            "%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n",
            "3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 300]/Contents 4 0 R>>endobj\n",
            "4 0 obj<</Length {}>>stream\n{}endstream endobj\ntrailer<</Root 1 0 R/Size 5>>\n%%EOF\n",
        ), stream.len(), stream);
        static NEXT: AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("yadatas-readers-{}-{n}.pdf", std::process::id()));
        std::fs::write(&path, pdf).unwrap();
        Arc::new(DocWorker::spawn(path, None).unwrap())
    }

    fn slow_start(worker: &Arc<DocWorker>, started: Sender<u32>, id: u32, stopped: Arc<AtomicBool>) -> impl FnOnce(bool) -> Reader + '_ {
        move |paused| {
            let engines: ReadEngines = Box::new(move |_, _| Ok(Box::new(Slow(started.clone(), id))));
            // Okuyucu iş parçacığındaki `assert` testi düşürmez: işaret sonda burada denetlenir.
            worker.start_reader(read_config(&Settings::default()), paused, engines, move |status| {
                stopped.fetch_or(status.state == ReadState::Stopped, Ordering::SeqCst);
            })
        }
    }

    fn started(events: &Receiver<u32>) -> u32 {
        events.recv_timeout(Duration::from_secs(30)).expect("tanıma başlamadı")
    }

    fn quiet(events: &Receiver<u32>) {
        assert_eq!(events.recv_timeout(Duration::from_millis(700)), Err(RecvTimeoutError::Timeout));
    }

    #[test]
    fn each_window_reads_only_its_active_document_and_jobs_pause_all() {
        let workers = [scan_worker(), scan_worker(), scan_worker()];
        let readers = Readers::default();
        let (tx, events) = channel();
        let stopped = Arc::new(AtomicBool::new(false));
        let focus = |window: &str, id: u32| {
            readers.focus(window, Some((id, 0)), slow_start(&workers[id as usize], tx.clone(), id, stopped.clone()));
        };
        focus("main", 0);
        assert_eq!(started(&events), 0);
        focus("w2", 1);
        assert_eq!(started(&events), 1);
        // Sekme değişimi: önceki belge bırakılır, öteki pencere sürer.
        focus("main", 2);
        assert_eq!(started(&events), 2);
        quiet(&events);

        let outer = readers.pause();
        let inner = readers.pause();
        // Duraklama sırasında kurulan okuyucu da bekler.
        readers.lock().docs.remove(&0);
        focus("main", 0);
        quiet(&events);
        drop(inner);
        quiet(&events);
        drop(outer);
        let mut resumed = [started(&events), started(&events)];
        resumed.sort();
        assert_eq!(resumed, [0, 1]);

        // Anahtar kapanır, açılır; dil değişir.
        readers.configure(ReadConfig { enabled: false, lang: OcrLang::Tr });
        quiet(&events);
        readers.configure(ReadConfig { enabled: true, lang: OcrLang::En });
        let mut again = [started(&events), started(&events)];
        again.sort();
        assert_eq!(again, [0, 1]);

        readers.focus("main", None, |_| unreachable!());
        workers[1].close_ocr();
        readers.focus("w2", None, |_| unreachable!());
        assert!(!readers.lock().docs.contains_key(&1));
        quiet(&events);
        assert!(!stopped.load(Ordering::SeqCst));
        for worker in workers {
            let path = worker.path();
            worker.close_ocr();
            drop(worker);
            let _ = std::fs::remove_file(path);
        }
    }

    /// İptali görmeyen motor (Windows gibi): `release` gelene kadar döner.
    struct Deaf(Sender<u32>, Arc<Mutex<Receiver<()>>>);
    impl OcrBackend for Deaf {
        fn recognize(&self, _: &[u8], _: u32, _: u32, _: &AtomicBool) -> Result<OcrPage, CoreError> {
            let _ = self.0.send(0);
            let _ = self.1.lock().unwrap().recv_timeout(Duration::from_secs(30));
            Err(CoreError::Cancelled)
        }
        fn max_dimension(&self) -> u32 { 100 }
    }

    #[test]
    fn exit_waits_for_reader_threads_but_not_forever() {
        let readers = Readers::default();
        assert!(readers.close_all(Duration::ZERO), "okuyucu yokken beklenmez");
        let worker = scan_worker();
        let (tx, events) = channel();
        let (release, gate) = channel();
        let gate = Arc::new(Mutex::new(gate));
        readers.focus("main", Some((0, 0)), |paused| {
            let engines: ReadEngines = Box::new(move |_, _| Ok(Box::new(Deaf(tx.clone(), gate.clone()))));
            worker.start_reader(read_config(&Settings::default()), paused, engines, |_| {})
        });
        started(&events);
        // Kapanan belgenin süren iş parçacığı da beklenir.
        readers.focus("main", None, |_| unreachable!());
        assert!(!readers.close_all(Duration::from_millis(100)));
        release.send(()).unwrap();
        assert!(readers.close_all(Duration::from_secs(30)));
        let path = worker.path();
        worker.close_ocr();
        drop(worker);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn ocr_text_payload_is_camel_case() {
        let status = ReadStatus { keys: vec!["0:0:0".into()], done: 1, total: 2, state: ReadState::Reading, cleared: true };
        assert_eq!(serde_json::to_value(OcrTextDto::new(7, status)).unwrap(),
            serde_json::json!({ "docId": 7, "keys": ["0:0:0"], "done": 1, "total": 2, "state": "reading", "cleared": true }));
    }

    #[test]
    fn real_tesseract_passes_the_trial() {
        for lang in [Lang::Tr, Lang::En] {
            assert_eq!(job_backend(lang, &AtomicBool::new(false)).unwrap().max_dimension(), 10_000);
        }
    }
}
