//! Arka planda okunan metin: yalnız bellekte durur; belgeye, geçmişe, `Workspace::page_text` ve `search`'e girmez.

use super::job::{OcrList, OcrTarget};
use super::tesseract::background_tesseract;
use super::{windows_backend, OcrBackend, OcrLang, OcrPage, OcrPageImage};
use crate::text::{TextChar, TextLine};
use crate::workspace::{rotated, Workspace};
use crate::{CoreError, DocWorker, PointPt, QuadPt, SearchHit};
use mupdf::pdf::PdfDocument;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

pub(crate) struct Word {
    text: Box<str>,
    space_before: bool,
    quad: QuadPt,
}

/// Anahtar: kaynağın içerik kimliği, sayfa, görünüm dönüşü. Kutular o görünümün çerçevesindedir; satırlar motorun sırasında.
pub(crate) type ReadText = HashMap<ContentKey, Arc<Vec<Vec<Word>>>>;

pub(crate) type ContentKey = (u64, u32, u16);

/// Okunacak sayfa ve okuma başladığındaki içerik kimliği.
pub(crate) struct ReadTarget {
    pub(crate) target: OcrTarget,
    uid: u64,
}

impl ReadTarget {
    pub(crate) fn content(&self) -> ContentKey {
        (self.uid, self.target.page.page, self.target.page.rotation)
    }
}

impl Workspace {
    /// Okuyucunun sayfası. Taranmamış sayfaya kendi anahtarıyla boş girdi yazılır: bir kez sınıflandırılır.
    pub(crate) fn scan_for_read(&mut self, index: u32) -> Result<Option<ReadTarget>, CoreError> {
        let target = self.read_target(index)?;
        if target.is_none() {
            let r = self.page_ref(index)?;
            self.read_text.insert((self.sources[r.source as usize].uid, r.page, r.rotation), Arc::default());
        }
        Ok(target)
    }

    /// `old` yerine gelen `new` kopyasında `touched` dışındaki sayfaların okunan metni taşınır.
    pub(crate) fn carry_to_copy(&mut self, old: u32, new: u32, touched: &[u32]) {
        if self.read_text.is_empty() {
            return;
        }
        let (from, to) = (&self.sources[old as usize], self.sources[new as usize].uid);
        let Ok(pdf) = PdfDocument::try_from(from.doc.inner.clone()) else { return };
        // Aynı sayfa nesnesi ağaçta iki kez durabilir: numarası farklı olsa da dokunulmuştur.
        let object = |page: u32| pdf.find_page(page as i32).and_then(|o| o.as_indirect()).ok();
        let changed: HashSet<_> = touched.iter().map(|&page| object(page)).collect();
        let carried: Vec<_> = self.read_text.iter()
            .filter(|(key, _)| key.0 == from.uid && !touched.contains(&key.1) && !changed.contains(&object(key.1)))
            .map(|(&(_, page, rotation), lines)| ((to, page, rotation), lines.clone()))
            .collect();
        self.read_text.extend(carried);
    }

    /// Ekran sırasıyla her sayfanın içerik anahtarı ve okunup okunmadığı.
    pub(crate) fn read_pages(&self) -> Vec<(ContentKey, bool)> {
        self.list.iter().map(|r| {
            let key = (self.sources[r.source as usize].uid, r.page, r.rotation);
            (key, self.read_text.contains_key(&key))
        }).collect()
    }

    pub(crate) fn read_target(&self, index: u32) -> Result<Option<ReadTarget>, CoreError> {
        Ok(self.ocr_target(index)?.map(|target| ReadTarget {
            uid: self.sources[target.page.source as usize].uid,
            target,
        }))
    }

    /// `true`: sayfaya metin yazıldı (sözcüksüz sayfa yalnız okunmuş sayılır).
    pub(crate) fn put_read_text(&mut self, read: ReadTarget, image: &OcrPageImage, words: &OcrPage) -> Result<bool, CoreError> {
        let ReadTarget { target, uid } = read;
        let page = target.page;
        // Bırakılan kaynak aynı kimlikle, sayfasız bir yer tutucu olarak kalır.
        let Some(source) = self.sources.get(page.source as usize).filter(|source| source.uid == uid && (page.page as usize) < source.sizes.len()) else {
            return Ok(false);
        };
        let failed = |_| CoreError::Internal("OCR text placement failed".into());
        let pdf = PdfDocument::try_from(source.doc.inner.clone()).map_err(failed)?;
        let pdf_page = pdf.load_pdf_page(page.page as i32).map_err(failed)?;
        let size = source.sizes[page.page as usize];
        let point = |p: mupdf::Point| {
            let r = crate::text::rotate_rect(crate::RectPt { x: p.x, y: p.y, w: 0., h: 0. }, size, page.rotation);
            PointPt { x: r.x, y: r.y }
        };
        // Sıra motorun okuma sırasıdır: konuma göre sıralamak iki sütunu karıştırırdı.
        let lines: Vec<Vec<Word>> = super::layer::word_quads(&pdf_page, image, words, &target.keep_out, &target.regions)?
            .into_iter()
            .map(|line| line.into_iter().map(|(text, space_before, [ul, ur, ll, lr])| Word {
                text: text.into(),
                space_before,
                quad: QuadPt { ul: point(ul), ur: point(ur), ll: point(ll), lr: point(lr) },
            }).collect())
            .collect();
        // Metinsiz sayfa da kaydedilir: okunmuş sayılır.
        let found = !lines.is_empty();
        self.read_text.insert((uid, page.page, page.rotation), Arc::new(lines));
        Ok(found)
    }

    /// Depoyu boşaltır. Dizi ekran sırasıyla her sayfada metin olup olmadığı; `true`: depoda (listede olmayan sayfalarınki dahil) metin vardı.
    pub(crate) fn clear_read_text(&mut self) -> (Vec<bool>, bool) {
        let held = self.read_pages().into_iter().map(|(key, _)| self.read_text.get(&key).is_some_and(|lines| !lines.is_empty())).collect();
        let any = self.read_text.values().any(|lines| !lines.is_empty());
        self.read_text.clear();
        (held, any)
    }

    /// Harf kutusu sözcük kutusunun harf sayısına bölünmesidir; arama ve seçim aynı kutuları kullanır.
    pub(crate) fn read_lines(&self, index: u32) -> Vec<TextLine> {
        let Ok(r) = self.page_ref(index) else { return Vec::new() };
        let key = (self.sources[r.source as usize].uid, r.page, r.rotation);
        let Some(lines) = self.read_text.get(&key) else { return Vec::new() };
        lines.iter().map(|line| {
            let mut chars = Vec::new();
            let mut previous: Option<QuadPt> = None;
            for word in line.iter() {
                let q = word.quad;
                if let Some(p) = previous.filter(|_| word.space_before) {
                    chars.push(TextChar { c: ' ', synthetic: false, quad: QuadPt { ul: p.ur, ur: q.ul, ll: p.lr, lr: q.ll } });
                }
                previous = Some(q);
                let count = word.text.chars().count() as f32;
                let at = |a: PointPt, b: PointPt, i: usize| {
                    let t = i as f32 / count;
                    PointPt { x: a.x + (b.x - a.x) * t, y: a.y + (b.y - a.y) * t }
                };
                chars.extend(word.text.chars().enumerate().map(|(i, c)| TextChar {
                    c,
                    synthetic: false,
                    quad: QuadPt { ul: at(q.ul, q.ur, i), ur: at(q.ul, q.ur, i + 1), ll: at(q.ll, q.lr, i), lr: at(q.ll, q.lr, i + 1) },
                }));
            }
            TextLine { chars }
        }).collect()
    }

    /// `search` + okunan metin: sayfa sırası, sayfa içinde önce gerçek eşleşmeler; sınır ortaktır.
    pub(crate) fn search_with_read_text(&self, needle: &str, from: u32, to: u32, max_hits: usize) -> Result<Vec<SearchHit>, CoreError> {
        let mut out = Vec::new();
        for page in from..to.min(self.list.len() as u32) {
            let left = max_hits - out.len();
            if left == 0 {
                break;
            }
            let mut hits: Vec<_> = self.search(needle, page, page + 1, left)?.into_iter().map(|hit| hit.rects).collect();
            let lines = self.read_lines(page);
            if !lines.is_empty() && !needle.trim().is_empty() {
                let r = self.page_ref(page)?;
                let view = rotated(self.sources[r.source as usize].sizes[r.page as usize], r.rotation);
                crate::text::add_dotless_hits(&mut hits, needle, lines, view, left);
            }
            out.extend(hits.into_iter().map(|rects| SearchHit { page, rects }));
        }
        Ok(out)
    }
}

/// Durum olayları en çok bu sıklıkta toplu gider.
const BATCH: Duration = Duration::from_millis(300);
/// Boştaki okuyucu düzenlemeleri bu aralıkla yoklar.
// shortcut: yoklama; işçiye değişiklik bildirimi eklenirse kalkar.
const POLL: Duration = Duration::from_millis(500);
/// Art arda bu kadar motor hatasında motor bırakılır.
const ENGINE_LIMIT: u32 = 3;
/// Arka plan resminin en uzun kenarı: bellek için motorun sınırından küçük.
const BACKGROUND_DIMENSION: u32 = 6000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadConfig {
    pub enabled: bool,
    pub lang: OcrLang,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadEngine {
    Windows,
    Tesseract,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadState {
    Reading,
    Done,
    Stopped,
}

#[derive(Clone, Debug)]
pub struct ReadStatus {
    /// Metni yeni gelen sayfaların anahtarları (`DocInfo::keys`).
    pub keys: Vec<String>,
    /// Okunmuş ya da taranmamış sayfa sayısı.
    pub done: u32,
    pub total: u32,
    pub state: ReadState,
    /// `keys` sayfalarının okunan metni silindi (dil ya da anahtar değişimi).
    pub cleared: bool,
}

pub type ReadEngines = Box<dyn Fn(ReadEngine, OcrLang) -> Result<Box<dyn OcrBackend>, CoreError> + Send>;

/// Windows arka ucu dil paketi yoksa `OcrUnavailable` döner; okuyucu o zaman Tesseract'a geçer.
pub fn system_engines() -> ReadEngines {
    Box::new(|engine, lang| match engine {
        ReadEngine::Windows => windows_backend(lang),
        ReadEngine::Tesseract => background_tesseract(lang),
    })
}

struct Orders {
    closed: bool,
    paused: bool,
    /// Görünen sayfa; `None`: belge pencerenin etkin belgesi değil.
    visible: Option<u32>,
    /// Belgeye her yeni odaklanışta artar.
    visit: u64,
    config: ReadConfig,
    changes: u64,
    /// Süren sayfanın iptal bayrağı.
    page: Arc<AtomicBool>,
}

pub(crate) struct ReadControl {
    orders: Mutex<Orders>,
    wake: Condvar,
}

impl ReadControl {
    pub(crate) fn new(config: ReadConfig, paused: bool) -> Self {
        let orders = Orders { closed: false, paused, visible: None, visit: 0, config, changes: 0, page: Arc::default() };
        Self { orders: Mutex::new(orders), wake: Condvar::new() }
    }

    fn lock(&self) -> MutexGuard<'_, Orders> {
        self.orders.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `change` `true` dönerse süren sayfa iptal edilir.
    fn order(&self, change: impl FnOnce(&mut Orders) -> bool) {
        let mut orders = self.lock();
        if change(&mut orders) {
            orders.page.store(true, Ordering::Relaxed);
        }
        orders.changes += 1;
        self.wake.notify_all();
    }

    pub(crate) fn close(&self) {
        self.order(|o| {
            o.closed = true;
            true
        });
    }
}

/// Okuyucunun dışarıdaki ucu; düşünce okuyucu durur.
pub struct Reader(pub(crate) Arc<ReadControl>, pub(crate) Weak<()>);

impl Reader {
    /// İş parçacığı yaşadıkça `strong_count` sıfırdan büyüktür.
    pub fn thread(&self) -> Weak<()> {
        self.1.clone()
    }

    pub fn focus(&self, visible: Option<u32>) {
        self.0.order(|o| {
            if o.visible.is_none() && visible.is_some() {
                o.visit += 1;
            }
            o.visible = visible;
            visible.is_none()
        });
    }

    pub fn set_paused(&self, paused: bool) {
        self.0.order(|o| {
            o.paused = paused;
            paused
        });
    }

    pub fn configure(&self, config: ReadConfig) {
        self.0.order(|o| {
            let changed = o.config != config;
            o.config = config;
            changed
        });
    }

    pub fn is_closed(&self) -> bool {
        self.0.lock().closed
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.0.close();
    }
}

type Sink = Box<dyn Fn(ReadStatus) + Send>;

/// İş parçacığı her nasıl biterse bitsin (panik dahil) okuyucu kapanır: sonraki odak yenisini kurar.
struct Closer {
    control: Arc<ReadControl>,
    sink: Sink,
}

impl Drop for Closer {
    fn drop(&mut self) {
        let ordered = self.control.lock().closed;
        self.control.close();
        // Kapatma istenmeden biten okuyucu: arayüzdeki halka dönüp durmasın.
        if !ordered {
            let status = ReadStatus { keys: Vec::new(), done: 0, total: 0, state: ReadState::Stopped, cleared: false };
            // Panik sürerken ikinci bir panik süreci kapatırdı.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (self.sink)(status)));
        }
    }
}

pub(crate) fn spawn_reader(worker: Weak<DocWorker>, control: Arc<ReadControl>, config: ReadConfig, engines: ReadEngines, sink: Sink) -> Weak<()> {
    let alive = Arc::new(());
    let thread = Arc::downgrade(&alive);
    std::thread::spawn(move || {
        // İlk yerel değişken: motordan ve okuyucunun belleğinden sonra düşer.
        let _alive = alive;
        let closer = Closer { control, sink };
        lower_priority();
        Book::new(config).run(&worker, &closer.control, &engines, &closer.sink);
    });
    thread
}

fn lower_priority() {
    #[cfg(windows)]
    unsafe {
        use ::windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}

/// Okuyucu iş parçacığının belleği.
struct Book {
    config: ReadConfig,
    engine: Option<Box<dyn OcrBackend>>,
    kind: ReadEngine,
    errors: u32,
    stopped: bool,
    /// Motorun okuyamadığı sayfalar: yeniden odaklanmak denetmez, yalnız motor ya da ayar değişimi.
    engine_failed: HashSet<ContentKey>,
    /// Başka nedenle okunamayan sayfalar: belgeye yeniden odaklanana kadar denenmez.
    failed: HashSet<ContentKey>,
    unsent: HashSet<ContentKey>,
    sent: Option<(u32, u32, ReadState)>,
    sent_at: Instant,
    visit: u64,
}

impl Book {
    fn new(config: ReadConfig) -> Self {
        Self {
            config,
            engine: None,
            kind: ReadEngine::Windows,
            errors: 0,
            stopped: false,
            engine_failed: HashSet::new(),
            failed: HashSet::new(),
            unsent: HashSet::new(),
            sent: None,
            sent_at: Instant::now(),
            visit: 0,
        }
    }

    /// İşçinin güçlü `Arc`'ı yalnız istek süresince tutulur.
    fn run(mut self, worker: &Weak<DocWorker>, control: &ReadControl, engines: &ReadEngines, sink: &Sink) {
        loop {
            let (seen, visible, visit, paused, config) = {
                let o = control.lock();
                if o.closed {
                    return;
                }
                (o.changes, o.visible, o.visit, o.paused, o.config)
            };
            let wait = |timeout: Option<Duration>| {
                let orders = control.lock();
                let same = |o: &mut Orders| o.changes == seen;
                match timeout {
                    Some(timeout) => drop(control.wake.wait_timeout_while(orders, timeout, same)),
                    None => drop(control.wake.wait_while(orders, same)),
                }
            };
            // Depoya yalnız bu iş parçacığı yazar: silme geç gelen bir sonucun arkasında kalmaz.
            if config != self.config {
                let Some((keys, total, held)) = worker.upgrade().and_then(|doc| doc.clear_read_text().ok()) else { return };
                self = Self { visit: self.visit, ..Self::new(config) };
                // Odak ya da anahtar ne olursa olsun, yeni sayfalardan önce.
                if held {
                    let state = if config.enabled { ReadState::Reading } else { ReadState::Done };
                    sink(ReadStatus { keys, done: 0, total, state, cleared: true });
                }
            }
            let Some(visible) = visible.filter(|_| config.enabled) else {
                // Uzun uyku: motorun belleği tutulmaz.
                self.engine = None;
                wait(None);
                continue;
            };
            let Some(pages) = worker.upgrade().and_then(|doc| doc.read_pages().ok()) else { return };
            let focused = visit != self.visit;
            if focused {
                self.visit = visit;
                self.failed.clear();
            }
            let visible = (visible as usize).min(pages.len().saturating_sub(1));
            let next = if self.stopped {
                None
            } else {
                pages.iter().enumerate()
                    .filter(|(_, (key, read, _))| !read && !self.engine_failed.contains(key) && !self.failed.contains(key))
                    .min_by_key(|(i, _)| (i.abs_diff(visible), *i < visible))
                    .map(|(i, (key, _, _))| (i as u32, *key))
            };
            self.report(&pages, visible, next.is_some(), focused, sink);
            let Some((index, key)) = next.filter(|_| !paused) else {
                wait(Some(if self.unsent.is_empty() { POLL } else { BATCH }));
                continue;
            };
            self.read(worker, control, seen, engines, index, key);
        }
    }

    fn report(&mut self, pages: &[(ContentKey, bool, String)], visible: usize, more: bool, focused: bool, sink: &Sink) {
        let done = pages.iter().filter(|(_, read, _)| *read).count() as u32;
        let state = match (self.stopped, more) {
            (true, _) => ReadState::Stopped,
            (false, true) => ReadState::Reading,
            (false, false) => ReadState::Done,
        };
        let total = pages.len() as u32;
        let changed = self.sent.is_none_or(|(sent, of, _)| (sent, of) != (done, total)) || !self.unsent.is_empty();
        // Görünen sayfa toplu gönderimi beklemez.
        let urgent = focused
            || self.sent.is_none_or(|(_, _, sent)| sent != state)
            || pages.get(visible).is_some_and(|(key, _, _)| self.unsent.contains(key));
        if !urgent && !(changed && self.sent_at.elapsed() >= BATCH) {
            return;
        }
        let mut keys: Vec<String> = Vec::new();
        for (key, _, name) in pages {
            if self.unsent.contains(key) && !keys.contains(name) {
                keys.push(name.clone());
            }
        }
        self.unsent.clear();
        self.sent = Some((done, total, state));
        self.sent_at = Instant::now();
        sink(ReadStatus { keys, done, total, state, cleared: false });
    }

    /// Tek sayfa. Tanıma sürerken işçi tutulmaz: kapatma beklemez.
    fn read(&mut self, worker: &Weak<DocWorker>, control: &ReadControl, seen: u64, engines: &ReadEngines, index: u32, mut key: ContentKey) {
        if self.engine.is_none() {
            match engines(self.kind, self.config.lang) {
                Ok(engine) => self.engine = Some(engine),
                Err(_) => return self.give_up(),
            }
        }
        let Some(engine) = &self.engine else { return };
        let cancel = {
            let mut o = control.lock();
            if o.changes != seen {
                return;
            }
            o.page = Arc::default();
            o.page.clone()
        };
        let limit = engine.max_dimension().min(BACKGROUND_DIMENSION);
        let Some(found) = worker.upgrade().map(|doc| doc.scan_list(index, limit)) else { return };
        let (target, list): (ReadTarget, OcrList) = match found {
            Ok(Some(found)) => found,
            // Taranmamış sayfayı işçi okunmuş saydı.
            Ok(None) => return,
            Err(_) => {
                self.failed.insert(key);
                return;
            }
        };
        key = target.content();
        let Ok(raster) = list.rasterise() else {
            self.failed.insert(key);
            return;
        };
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let words = engine.recognize(&raster.pixels, raster.image.width, raster.image.height, &cancel);
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        match words {
            // Motor arka plana kapalı.
            Err(CoreError::OcrUnavailable) => self.give_up(),
            Err(_) => {
                self.engine_failed.insert(key);
                self.errors += 1;
                if self.errors >= ENGINE_LIMIT {
                    self.give_up();
                }
            }
            Ok(words) => {
                self.errors = 0;
                let Some(stored) = worker.upgrade().map(|doc| doc.put_read_text(target, raster.image, words)) else { return };
                match stored {
                    // Metinsiz sayfanın anahtarı gönderilmez: arayüz anahtarı "metin seçilebilir" sayar.
                    Ok(true) => {
                        self.unsent.insert(key);
                    }
                    Ok(false) => {}
                    Err(_) => {
                        self.failed.insert(key);
                    }
                }
            }
        }
    }

    /// Windows'tan Tesseract'a geçer; Tesseract'ta okuma durur.
    fn give_up(&mut self) {
        self.engine = None;
        self.errors = 0;
        match self.kind {
            ReadEngine::Windows => {
                self.kind = ReadEngine::Tesseract;
                self.engine_failed.clear();
                self.failed.clear();
            }
            ReadEngine::Tesseract => self.stopped = true,
        }
    }
}
