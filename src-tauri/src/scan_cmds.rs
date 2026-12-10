//! Tara komutları: fotoğraf önbelleği (çalışma kopyası JPEG baytı), önizleme ve PDF oluşturma.
use crate::dto::ErrorDto;
use crate::windows::{Phase, Windows};
use pdf_core::scan::{
    build_pdf, decode_work_jpeg, detect_quad, encode_preview, encode_work_jpeg, full_quad, load_photo, quad_valid,
    render_page, Adjust, FileStamp, PageImage, PhotoError, Quad, ScanBuildError, ScanPage,
};
use pdf_core::scan::image::RgbImage;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering::Relaxed},
    Arc, Condvar, Mutex, MutexGuard,
};
use tauri::ipc::Response;
use tauri::{AppHandle, Emitter, EventTarget, Manager, State, WebviewWindow};

/// Önbellekte pencere başına en çok bu kadar kayıt (geri al için çıkarılanlar da kalır; arayüz listede 200 ile sınırlar).
const MAX_ENTRIES: usize = 400;
/// Çözülmüş çalışma kopyası için LRU boyutu.
const DECODED_LRU: usize = 3;
const WORK_EDGE: u32 = 2000;
const THUMB_EDGE: u32 = 160;
const PREVIEW_EDGE: std::ops::RangeInclusive<u32> = 400..=2400;

fn clamp_edge(max_edge: u32) -> u32 {
    max_edge.clamp(*PREVIEW_EDGE.start(), *PREVIEW_EDGE.end())
}

type QuadDto = [[f32; 2]; 4];

fn to_quad(q: &QuadDto) -> Quad {
    Quad(q.map(|p| (p[0], p[1])))
}

fn from_quad(q: &Quad) -> QuadDto {
    q.0.map(|p| [p.0, p.1])
}

#[derive(Serialize)]
#[serde(untagged)]
pub(crate) enum ScanAddDto {
    Ok(AddOk),
    Err(AddErr),
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AddOk {
    path: String,
    ok: bool,
    id: u32,
    quad: QuadDto,
    auto_quad: Option<QuadDto>,
    w: u32,
    h: u32,
}

#[derive(Serialize)]
pub(crate) struct AddErr {
    path: String,
    ok: bool,
    error: &'static str,
}

#[derive(Serialize)]
#[serde(untagged)]
pub(crate) enum ScanBuildDto {
    Built { path: String },
    Changed { changed: usize },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ScanPageDto {
    id: u32,
    quad: QuadDto,
    adjust: Adjust,
}

fn photo_error(e: PhotoError) -> &'static str {
    match e {
        PhotoError::Unreadable => "unreadable",
        PhotoError::Unsupported => "unsupported",
        PhotoError::HeicMissing => "heicMissing",
        PhotoError::HevcMissing => "hevcMissing",
        PhotoError::FileTooLarge => "fileTooLarge",
        PhotoError::TooManyPixels => "tooManyPixels",
    }
}

/// Arayüzden gelen düzeltme değerleri ve dörtgen sınırda doğrulanır; çekirdek geçersiz değerle çağrılmaz.
fn check_adjust(a: &Adjust) -> Result<(), ErrorDto> {
    let ok = matches!(a.rotation, 0 | 90 | 180 | 270) && (-50..=50).contains(&a.brightness) && (-50..=50).contains(&a.contrast);
    if ok { Ok(()) } else { Err(ErrorDto::code("badAdjust")) }
}

fn check_quad(q: &QuadDto, orig: (u32, u32)) -> Result<Quad, ErrorDto> {
    let q = to_quad(q);
    if quad_valid(&q, orig.0, orig.1) { Ok(q) } else { Err(ErrorDto::code("badQuad")) }
}

struct Entry {
    owner: String,
    path: PathBuf,
    /// Yönlü tam boyut.
    orig: (u32, u32),
    stamp: FileStamp,
    work_jpeg: Arc<Vec<u8>>,
}

#[derive(Default)]
struct Cache {
    next_id: u32,
    entries: HashMap<u32, Entry>,
    /// En eski önce; en çok `DECODED_LRU` kayıt.
    decoded: Vec<(u32, Arc<RgbImage>)>,
}

impl Cache {
    fn owned(&self, label: &str, id: u32) -> Result<&Entry, ErrorDto> {
        self.entries.get(&id).filter(|e| e.owner == label).ok_or(ErrorDto::code("not_found"))
    }

    fn touch(&mut self, id: u32) -> Option<Arc<RgbImage>> {
        let at = self.decoded.iter().position(|(i, _)| *i == id)?;
        let item = self.decoded.remove(at);
        let img = item.1.clone();
        self.decoded.push(item);
        Some(img)
    }

    fn put(&mut self, id: u32, img: Arc<RgbImage>) {
        self.decoded.retain(|(i, _)| *i != id);
        self.decoded.push((id, img));
        if self.decoded.len() > DECODED_LRU {
            self.decoded.remove(0);
        }
    }
}

#[derive(Default)]
struct WindowJob {
    active: Option<Arc<Job>>,
    pending_cancel: Option<u32>,
    last_id: Option<u32>,
}

struct Job {
    id: u32,
    cancel: AtomicBool,
}

#[derive(Default)]
struct Inner {
    cache: Mutex<Cache>,
    jobs: Mutex<HashMap<String, WindowJob>>,
    finished: Condvar,
    /// Çalışma kopyası çözümü ve önizleme çizimi sırayla (bellek bütçesi).
    decode: Mutex<()>,
    #[cfg(test)]
    decodes: std::sync::atomic::AtomicUsize,
}

#[derive(Default, Clone)]
pub(crate) struct ScanState(Arc<Inner>);

struct ActiveJob {
    state: ScanState,
    window: String,
    job: Arc<Job>,
}

impl Drop for ActiveJob {
    fn drop(&mut self) {
        let mut jobs = self.state.jobs();
        if let Some(slot) = jobs.get_mut(&self.window) {
            slot.active = None;
            self.state.0.finished.notify_all();
        }
    }
}

impl ScanState {
    fn cache(&self) -> MutexGuard<'_, Cache> {
        self.0.cache.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn jobs(&self) -> MutexGuard<'_, HashMap<String, WindowJob>> {
        self.0.jobs.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn count(&self, label: &str) -> usize {
        self.cache().entries.values().filter(|e| e.owner == label).count()
    }

    /// Pencere kapanırken kayıt eklenip sızmasın diye pencere kaydı kilidi altında eklenir.
    fn insert(&self, windows: &Windows, label: &str, entry: Entry) -> Result<Result<u32, ()>, ErrorDto> {
        let windows = windows.lock();
        // Kapatma sorusu "Vazgeç" ile dönebilir (Closing → Open); yalnız yok olmuş pencere reddedilir.
        if !matches!(windows.phase(label), Some(Phase::Open | Phase::Closing)) {
            return Err(ErrorDto::code("cancelled"));
        }
        let mut cache = self.cache();
        if cache.entries.values().filter(|e| e.owner == label).count() >= MAX_ENTRIES {
            return Ok(Err(()));
        }
        cache.next_id += 1;
        let id = cache.next_id;
        cache.entries.insert(id, entry);
        Ok(Ok(id))
    }

    fn release(&self, label: &str, ids: &[u32]) {
        let mut cache = self.cache();
        for id in ids {
            if cache.entries.get(id).is_some_and(|e| e.owner == label) {
                cache.entries.remove(id);
                cache.decoded.retain(|(i, _)| i != id);
            }
        }
    }

    fn release_window(&self, label: &str) {
        let mut cache = self.cache();
        cache.entries.retain(|_, e| e.owner != label);
        let Cache { entries, decoded, .. } = &mut *cache;
        decoded.retain(|(i, _)| entries.contains_key(i));
    }

    fn begin(&self, windows: &Windows, label: &str, id: u32) -> Result<ActiveJob, ErrorDto> {
        // Pencere kaydı ile iş kaydı arasında kapanış araya girmesin.
        let windows = windows.lock();
        if windows.phase(label) != Some(Phase::Open) {
            return Err(ErrorDto::code("cancelled"));
        }
        let mut jobs = self.jobs();
        let slot = jobs.entry(label.to_owned()).or_default();
        if slot.active.is_some() {
            return Err(ErrorDto::code("busy"));
        }
        let cancelled = slot.pending_cancel.take() == Some(id);
        slot.last_id = Some(id);
        let job = Arc::new(Job { id, cancel: AtomicBool::new(cancelled) });
        slot.active = Some(job.clone());
        Ok(ActiveJob { state: self.clone(), window: label.to_owned(), job })
    }

    fn request_cancel(&self, windows: &Windows, label: &str, id: u32) {
        let windows = windows.lock();
        // Kapanış beklerken de iptal geçerli (insert ile aynı).
        if !matches!(windows.phase(label), Some(Phase::Open | Phase::Closing)) {
            return;
        }
        let mut jobs = self.jobs();
        let slot = jobs.entry(label.to_owned()).or_default();
        if let Some(job) = slot.active.as_ref().filter(|job| job.id == id) {
            job.cancel.store(true, Relaxed);
        } else if slot.last_id != Some(id) {
            // İptal komutu asenkron iş kaydından önce ulaşabilir.
            slot.pending_cancel = Some(id);
        }
    }

    pub(crate) fn cancel(&self, label: &str) {
        if let Some(job) = self.jobs().get(label).and_then(|slot| slot.active.as_ref()) {
            job.cancel.store(true, Relaxed);
        }
    }

    /// Pencere yok edilirken: iş iptal edilir, bitmesi beklenir, sonra pencerenin kayıtları bırakılır.
    pub(crate) fn cancel_and_wait(&self, label: &str) {
        let mut jobs = self.jobs();
        if let Some(job) = jobs.get(label).and_then(|slot| slot.active.as_ref()) {
            job.cancel.store(true, Relaxed);
            jobs = self
                .0
                .finished
                .wait_while(jobs, |jobs| jobs.get(label).is_some_and(|slot| slot.active.is_some()))
                .unwrap_or_else(|e| e.into_inner());
        }
        jobs.remove(label);
        drop(jobs);
        self.release_window(label);
    }

    /// Çözülmüş çalışma kopyası (LRU) ve yönlü tam boyut; çözme kilit dışında yapılır.
    fn work_image(&self, label: &str, id: u32) -> Result<(Arc<RgbImage>, (u32, u32)), ErrorDto> {
        let (jpeg, orig) = {
            let mut cache = self.cache();
            let entry = cache.owned(label, id)?;
            let (jpeg, orig) = (entry.work_jpeg.clone(), entry.orig);
            if let Some(img) = cache.touch(id) {
                return Ok((img, orig));
            }
            (jpeg, orig)
        };
        #[cfg(test)]
        self.0.decodes.fetch_add(1, Relaxed);
        let img = Arc::new(decode_work_jpeg(&jpeg).map_err(|_| ErrorDto::code("internal"))?);
        let mut cache = self.cache();
        // Çözülürken bırakılmış olabilir.
        if cache.entries.contains_key(&id) {
            cache.put(id, img.clone());
        }
        Ok((img, orig))
    }
}

/// Bir yolu okur, köşelerini bulur ve önbelleğe koyar.
fn add_one(state: &ScanState, windows: &Windows, label: &str, path: &str) -> Result<ScanAddDto, ErrorDto> {
    let err = |error| Ok(ScanAddDto::Err(AddErr { path: path.to_owned(), ok: false, error }));
    if state.count(label) >= MAX_ENTRIES {
        return err("limit");
    }
    let photo = match load_photo(Path::new(path), WORK_EDGE) {
        Ok(p) => p,
        Err(e) => return err(photo_error(e)),
    };
    let (orig, stamp) = ((photo.orig_w, photo.orig_h), photo.stamp);
    let auto = detect_quad(&photo.work, photo.scale());
    let Ok(work_jpeg) = encode_work_jpeg(&photo.work) else { return err("unreadable") };
    drop(photo);
    let entry = Entry { owner: label.to_owned(), path: PathBuf::from(path), orig, stamp, work_jpeg: Arc::new(work_jpeg) };
    match state.insert(windows, label, entry)? {
        Ok(id) => Ok(ScanAddDto::Ok(AddOk {
            path: path.to_owned(),
            ok: true,
            id,
            quad: from_quad(&auto.unwrap_or_else(|| full_quad(orig.0, orig.1))),
            auto_quad: auto.as_ref().map(from_quad),
            w: orig.0,
            h: orig.1,
        })),
        Err(()) => err("limit"),
    }
}

/// Sırayla, her yol için bir sonuç.
fn add_paths(state: &ScanState, windows: &Windows, label: &str, paths: &[String]) -> Result<Vec<ScanAddDto>, ErrorDto> {
    add_paths_hooked(state, windows, label, paths, |_| {})
}

/// Hata yarıda gelirse o çağrıda eklenenler bırakılır (arayüz kimlikleri hiç görmez).
fn add_paths_hooked(
    state: &ScanState,
    windows: &Windows,
    label: &str,
    paths: &[String],
    mut after_each: impl FnMut(usize),
) -> Result<Vec<ScanAddDto>, ErrorDto> {
    let mut out = Vec::with_capacity(paths.len());
    for (i, p) in paths.iter().enumerate() {
        match add_one(state, windows, label, p) {
            Ok(dto) => out.push(dto),
            Err(e) => {
                let ids: Vec<u32> = out.iter().filter_map(|d| if let ScanAddDto::Ok(ok) = d { Some(ok.id) } else { None }).collect();
                state.release(label, &ids);
                return Err(e);
            }
        }
        after_each(i);
    }
    Ok(out)
}

/// Önizleme için sayfayı çalışma kopyasından çizer; ölçek eksen başına (çalışma / tam boyut).
fn render_preview(state: &ScanState, label: &str, id: u32, quad: &QuadDto, adjust: &Adjust, max_edge: u32) -> Result<PageImage, ErrorDto> {
    check_adjust(adjust)?;
    let (work, orig) = state.work_image(label, id)?;
    let quad = check_quad(quad, orig)?;
    let scale = (work.width() as f32 / orig.0 as f32, work.height() as f32 / orig.1 as f32);
    Ok(render_page(&work, scale, &quad, adjust, max_edge))
}

fn preview_bytes(state: &ScanState, label: &str, id: u32, quad: &QuadDto, adjust: &Adjust, max_edge: u32) -> Result<Vec<u8>, ErrorDto> {
    // Aynı anda tek çözüm; kilitten sonra LRU yeniden denenir, paralel istekler aynı kopyayı bir kez çözer.
    let _decode = state.0.decode.lock().unwrap_or_else(|e| e.into_inner());
    Ok(encode_preview(&render_preview(state, label, id, quad, adjust, max_edge)?)?)
}

/// Kimlikleri önbellekten çözer, doğrular ve PDF'i yazar.
fn run_build(
    state: &ScanState,
    label: &str,
    pages: &[ScanPageDto],
    out_dir: &Path,
    stem: &str,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(usize, usize),
) -> Result<ScanBuildDto, ErrorDto> {
    let resolved = resolve_pages(state, label, pages)?;
    match build_pdf(&resolved, out_dir, stem, progress, cancel) {
        Ok(path) => Ok(ScanBuildDto::Built { path: path.to_string_lossy().into_owned() }),
        Err(ScanBuildError::Changed { index }) => Ok(ScanBuildDto::Changed { changed: index }),
        Err(ScanBuildError::Cancelled) => Err(ErrorDto::code("cancelled")),
        Err(ScanBuildError::Core(e)) => Err(e.into()),
    }
}

fn resolve_pages(state: &ScanState, label: &str, pages: &[ScanPageDto]) -> Result<Vec<ScanPage>, ErrorDto> {
    let cache = state.cache();
    pages
        .iter()
        .map(|p| {
            let entry = cache.owned(label, p.id)?;
            check_adjust(&p.adjust)?;
            let quad = check_quad(&p.quad, entry.orig)?;
            Ok(ScanPage { path: entry.path.clone(), quad, adjust: p.adjust, stamp: entry.stamp, orig: entry.orig })
        })
        .collect()
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, ErrorDto> + Send + 'static) -> Result<T, ErrorDto> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|_| ErrorDto::code("internal"))?
}

#[tauri::command]
pub(crate) async fn scan_add(
    app: AppHandle,
    window: WebviewWindow,
    state: State<'_, ScanState>,
    paths: Vec<String>,
) -> Result<Vec<ScanAddDto>, ErrorDto> {
    let (state, label) = (state.inner().clone(), window.label().to_owned());
    blocking(move || add_paths(&state, &app.state::<Windows>(), &label, &paths)).await
}

#[tauri::command]
pub(crate) fn scan_source(window: WebviewWindow, state: State<'_, ScanState>, id: u32) -> Result<Response, ErrorDto> {
    let jpeg = state.cache().owned(window.label(), id)?.work_jpeg.clone();
    Ok(Response::new(jpeg.to_vec()))
}

/// Renkli ve gri JPEG, siyah-beyaz PNG döner (arayüz MIME'ı `adjust.color`'dan seçer).
#[tauri::command]
pub(crate) async fn scan_preview(
    window: WebviewWindow,
    state: State<'_, ScanState>,
    id: u32,
    quad: QuadDto,
    adjust: Adjust,
    max_edge: u32,
) -> Result<Response, ErrorDto> {
    let (state, label) = (state.inner().clone(), window.label().to_owned());
    let max_edge = clamp_edge(max_edge);
    blocking(move || preview_bytes(&state, &label, id, &quad, &adjust, max_edge).map(Response::new)).await
}

#[tauri::command]
pub(crate) async fn scan_thumb(window: WebviewWindow, state: State<'_, ScanState>, id: u32, quad: QuadDto, adjust: Adjust) -> Result<Response, ErrorDto> {
    let (state, label) = (state.inner().clone(), window.label().to_owned());
    blocking(move || preview_bytes(&state, &label, id, &quad, &adjust, THUMB_EDGE).map(Response::new)).await
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct ScanProgress {
    job_id: u32,
    done: usize,
    total: usize,
}

#[tauri::command]
pub(crate) async fn scan_build(
    app: AppHandle,
    window: WebviewWindow,
    state: State<'_, ScanState>,
    pages: Vec<ScanPageDto>,
    out_dir: PathBuf,
    stem: String,
    job_id: u32,
) -> Result<ScanBuildDto, ErrorDto> {
    let (state, label) = (state.inner().clone(), window.label().to_owned());
    // Geçersiz değerle iş kaydı açılmaz.
    resolve_pages(&state, &label, &pages)?;
    let active = state.begin(&app.state::<Windows>(), &label, job_id)?;
    blocking(move || {
        let cancel = &active.job.cancel;
        let mut progress = |done, total| {
            if !cancel.load(Relaxed) {
                let _ = app.emit_to(EventTarget::webview_window(&active.window), "scan-progress", ScanProgress { job_id, done, total });
            }
        };
        run_build(&active.state, &active.window, &pages, &out_dir, &stem, cancel, &mut progress)
    })
    .await
}

#[tauri::command]
pub(crate) fn scan_cancel(app: AppHandle, window: WebviewWindow, state: State<'_, ScanState>, job_id: u32) {
    state.request_cancel(&app.state::<Windows>(), window.label(), job_id);
}

#[tauri::command]
pub(crate) fn scan_release(window: WebviewWindow, state: State<'_, ScanState>, ids: Vec<u32>) {
    state.release(window.label(), &ids);
}

#[cfg(test)]
mod tests {
    use super::*;
    use pdf_core::scan::image;
    use std::time::Duration;

    const ADJ: Adjust = Adjust {
        rotation: 0,
        color: pdf_core::scan::ColorMode::Color,
        brightness: 0,
        contrast: 0,
        shadow: false,
        size: pdf_core::scan::ScanSize::Own,
    };

    /// "main" hazır gelir; ikinci pencere "w2".
    fn open_windows(labels: &[&str]) -> Windows {
        let windows = Windows::default();
        for l in labels {
            if *l != "main" {
                assert_eq!(windows.next_label(), *l);
            }
            assert!(windows.lock().open(l));
        }
        windows
    }

    /// Eğimli renk geçişli deneme görüntüsü.
    fn gradient(w: u32, h: u32) -> RgbImage {
        RgbImage::from_fn(w, h, |x, y| image::Rgb([(x * 255 / w) as u8, (y * 255 / h) as u8, ((x + y) * 255 / (w + h)) as u8]))
    }

    fn photo_file(dir: &Path, name: &str, w: u32, h: u32) -> String {
        std::fs::create_dir_all(dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, encode_work_jpeg(&gradient(w, h)).unwrap()).unwrap();
        path.to_string_lossy().into_owned()
    }

    fn fake_entry(owner: &str) -> Entry {
        let jpeg = encode_work_jpeg(&gradient(40, 30)).unwrap();
        Entry {
            owner: owner.into(),
            path: PathBuf::from("yok.jpg"),
            orig: (40, 30),
            stamp: FileStamp { len: 0, modified: std::time::SystemTime::UNIX_EPOCH },
            work_jpeg: Arc::new(jpeg),
        }
    }

    fn id_of(dto: &ScanAddDto) -> u32 {
        match dto {
            ScanAddDto::Ok(ok) => ok.id,
            ScanAddDto::Err(e) => panic!("beklenmeyen hata: {}", e.error),
        }
    }

    fn page(id: u32, w: u32, h: u32) -> ScanPageDto {
        ScanPageDto { id, quad: from_quad(&full_quad(w, h)), adjust: ADJ }
    }

    #[test]
    fn scan_add_same_path_twice_gives_two_ids() {
        let (windows, state) = (open_windows(&["main"]), ScanState::default());
        let path = photo_file(&crate::testtmp::dir("scan-twice"), "a.jpg", 120, 90);
        let out = add_paths(&state, &windows, "main", &[path.clone(), path]).unwrap();
        let (a, b) = (id_of(&out[0]), id_of(&out[1]));
        assert_ne!(a, b);
        assert_eq!(state.count("main"), 2);
        // Kopyalar bağımsız: biri bırakılınca öteki kalır.
        state.release("main", &[a]);
        assert!(state.cache().owned("main", b).is_ok());
        assert!(state.cache().owned("main", a).is_err());
    }

    #[test]
    fn scan_release_frees_entries() {
        let (windows, state) = (open_windows(&["main", "w2"]), ScanState::default());
        let mine = (0..3).map(|_| state.insert(&windows, "main", fake_entry("main")).unwrap().unwrap()).collect::<Vec<_>>();
        let theirs = state.insert(&windows, "w2", fake_entry("w2")).unwrap().unwrap();
        state.work_image("main", mine[0]).unwrap();
        // Başka pencerenin kaydı bırakılamaz.
        state.release("main", &[theirs]);
        assert_eq!(state.count("w2"), 1);
        state.release("main", &mine);
        assert_eq!(state.count("main"), 0);
        assert!(state.cache().decoded.is_empty());
        assert!(state.work_image("main", mine[0]).is_err());
    }

    #[test]
    fn scan_add_limit_400_returns_limit() {
        let (windows, state) = (open_windows(&["main", "w2"]), ScanState::default());
        for _ in 0..MAX_ENTRIES {
            state.insert(&windows, "main", fake_entry("main")).unwrap().unwrap();
        }
        // Sınır pencere başınadır.
        state.insert(&windows, "w2", fake_entry("w2")).unwrap().unwrap();
        assert!(state.insert(&windows, "main", fake_entry("main")).unwrap().is_err());
        let path = photo_file(&crate::testtmp::dir("scan-limit"), "a.jpg", 60, 40);
        let out = add_paths(&state, &windows, "main", &[path]).unwrap();
        assert!(matches!(&out[0], ScanAddDto::Err(e) if e.error == "limit" && !e.ok));
        assert_eq!(state.count("main"), MAX_ENTRIES);
    }

    #[test]
    fn scan_build_second_call_while_running_is_rejected() {
        let (windows, state) = (open_windows(&["main", "w2"]), ScanState::default());
        let first = state.begin(&windows, "main", 1).unwrap();
        assert_eq!(state.begin(&windows, "main", 2).err().unwrap().code, "busy");
        // Başka pencere etkilenmez.
        drop(state.begin(&windows, "w2", 3).unwrap());
        drop(first);
        drop(state.begin(&windows, "main", 4).unwrap());
    }

    #[test]
    fn cancel_during_closing_is_honoured() {
        let (windows, state) = (open_windows(&["main", "w2"]), ScanState::default());
        let active = state.begin(&windows, "w2", 5).unwrap();
        windows.lock().retire("w2", &crate::pending::PendingPaths::new());
        assert_eq!(windows.lock().phase("w2"), Some(Phase::Closing));
        state.request_cancel(&windows, "w2", 5);
        assert!(active.job.cancel.load(Relaxed));
    }

    #[test]
    fn scan_cancel_before_registration_cancels() {
        let (windows, state) = (open_windows(&["main"]), ScanState::default());
        let dir = crate::testtmp::dir("scan-early-cancel");
        let path = photo_file(&dir, "a.jpg", 120, 90);
        let id = id_of(&add_paths(&state, &windows, "main", &[path]).unwrap()[0]);
        state.request_cancel(&windows, "main", 7);
        let active = state.begin(&windows, "main", 7).unwrap();
        assert!(active.job.cancel.load(Relaxed));
        let out = dir.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let err = run_build(&state, "main", &[page(id, 120, 90)], &out, "Tarama", &active.job.cancel, &mut |_, _| {}).err().unwrap();
        assert_eq!(err.code, "cancelled");
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 0);
        drop(active);
        // Başka işe ait iptal sonrakini etkilemez.
        state.request_cancel(&windows, "main", 8);
        let next = state.begin(&windows, "main", 9).unwrap();
        assert!(!next.job.cancel.load(Relaxed));
    }

    #[test]
    fn scan_consecutive_builds_work() {
        let (windows, state) = (open_windows(&["main"]), ScanState::default());
        let dir = crate::testtmp::dir("scan-two-builds");
        let path = photo_file(&dir, "a.jpg", 120, 90);
        let id = id_of(&add_paths(&state, &windows, "main", &[path]).unwrap()[0]);
        let out = dir.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let mut paths = Vec::new();
        for job in 1..=2 {
            let active = state.begin(&windows, "main", job).unwrap();
            let mut steps = Vec::new();
            let dto = run_build(&state, "main", &[page(id, 120, 90), page(id, 120, 90)], &out, "Tarama", &active.job.cancel, &mut |d, t| steps.push((d, t)))
                .map_err(|e| e.code)
                .unwrap();
            assert_eq!(steps, [(1, 2), (2, 2)]);
            match dto {
                ScanBuildDto::Built { path } => paths.push(path),
                ScanBuildDto::Changed { .. } => panic!("değişmedi"),
            }
        }
        assert_ne!(paths[0], paths[1]);
        assert!(paths.iter().all(|p| Path::new(p).is_file()));
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 2);
    }

    #[test]
    fn scan_build_reports_changed_photo_index() {
        let (windows, state) = (open_windows(&["main"]), ScanState::default());
        let dir = crate::testtmp::dir("scan-changed");
        let a = photo_file(&dir, "a.jpg", 120, 90);
        let b = photo_file(&dir, "b.jpg", 120, 90);
        let ids: Vec<u32> = add_paths(&state, &windows, "main", &[a, b.clone()]).unwrap().iter().map(id_of).collect();
        std::fs::remove_file(b).unwrap();
        let out = dir.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let active = state.begin(&windows, "main", 1).unwrap();
        let dto = run_build(&state, "main", &[page(ids[0], 120, 90), page(ids[1], 120, 90)], &out, "T", &active.job.cancel, &mut |_, _| {});
        assert!(matches!(dto, Ok(ScanBuildDto::Changed { changed: 1 })));
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 0);
    }

    #[test]
    fn scan_window_close_releases_its_entries_and_cancels_build() {
        let (windows, state) = (open_windows(&["main", "w2"]), ScanState::default());
        let mine = state.insert(&windows, "main", fake_entry("main")).unwrap().unwrap();
        let theirs = state.insert(&windows, "w2", fake_entry("w2")).unwrap().unwrap();
        state.work_image("main", mine).unwrap();
        let active = state.begin(&windows, "main", 1).unwrap();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                state.cancel_and_wait("main");
                done_tx.send(()).unwrap();
            });
            let until = std::time::Instant::now() + Duration::from_secs(5);
            while !active.job.cancel.load(Relaxed) && std::time::Instant::now() < until {
                std::thread::yield_now();
            }
            assert!(active.job.cancel.load(Relaxed));
            // İş bitmeden kayıtlar bırakılmaz ve bekleme sürer.
            assert!(done_rx.recv_timeout(Duration::from_millis(100)).is_err());
            assert_eq!(state.count("main"), 1);
            drop(active);
            done_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        });
        assert_eq!(state.count("main"), 0);
        assert!(state.cache().decoded.is_empty());
        assert!(state.cache().owned("w2", theirs).is_ok());
    }

    #[test]
    fn scan_rejects_invalid_quad_and_adjust() {
        let (windows, state) = (open_windows(&["main", "w2"]), ScanState::default());
        let id = state.insert(&windows, "main", fake_entry("main")).unwrap().unwrap();
        let ok_quad = from_quad(&full_quad(40, 30));
        let code = |quad: QuadDto, adjust: Adjust| render_preview(&state, "main", id, &quad, &adjust, 400).err().map(|e| e.code);
        assert_eq!(code(ok_quad, ADJ), None);
        // Kendini kesen, fotoğraf dışına taşan, küçük ve sayı olmayan dörtgenler.
        assert_eq!(code([[0.0, 0.0], [40.0, 30.0], [40.0, 0.0], [0.0, 30.0]], ADJ), Some("badQuad"));
        assert_eq!(code([[0.0, 0.0], [41.0, 0.0], [40.0, 30.0], [0.0, 30.0]], ADJ), Some("badQuad"));
        assert_eq!(code([[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0]], ADJ), Some("badQuad"));
        assert_eq!(code([[f32::NAN, 0.0], [40.0, 0.0], [40.0, 30.0], [0.0, 30.0]], ADJ), Some("badQuad"));
        for adjust in [
            Adjust { rotation: 45, ..ADJ },
            Adjust { rotation: 360, ..ADJ },
            Adjust { brightness: 51, ..ADJ },
            Adjust { brightness: -51, ..ADJ },
            Adjust { contrast: 51, ..ADJ },
            Adjust { contrast: -51, ..ADJ },
        ] {
            assert_eq!(code(ok_quad, adjust), Some("badAdjust"));
        }
        assert_eq!(code(ok_quad, Adjust { rotation: 270, brightness: -50, contrast: 50, ..ADJ }), None);
        // Yapım da aynı doğrulamadan geçer; başka pencerenin kimliği çözülmez.
        let bad = ScanPageDto { id, quad: [[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0]], adjust: ADJ };
        assert_eq!(resolve_pages(&state, "main", &[bad]).err().unwrap().code, "badQuad");
        assert_eq!(resolve_pages(&state, "w2", &[page(id, 40, 30)]).err().unwrap().code, "not_found");
    }

    #[test]
    fn scan_preview_uses_per_axis_scale() {
        let (windows, state) = (open_windows(&["main"]), ScanState::default());
        // Tam boyut 400x300; çalışma kopyası 200x100 (eksenlere göre farklı ölçek 0,5 ve 1/3).
        let full = gradient(400, 300);
        let work = image::imageops::resize(&full, 200, 100, image::imageops::FilterType::Triangle);
        let mut entry = fake_entry("main");
        entry.orig = (400, 300);
        entry.work_jpeg = Arc::new(encode_work_jpeg(&work).unwrap());
        let id = state.insert(&windows, "main", entry).unwrap().unwrap();
        let quad: QuadDto = [[40.0, 30.0], [360.0, 30.0], [360.0, 270.0], [40.0, 270.0]];
        let PageImage::Rgb(got) = render_preview(&state, "main", id, &quad, &ADJ, 200).unwrap() else { panic!("renkli bekleniyordu") };
        let PageImage::Rgb(want) = render_page(&full, (1.0, 1.0), &to_quad(&quad), &ADJ, 200) else { panic!("renkli bekleniyordu") };
        assert_eq!(got.dimensions(), want.dimensions());
        let sum: u64 = got.as_raw().iter().zip(want.as_raw()).map(|(a, b)| u64::from(a.abs_diff(*b))).sum();
        let mean = sum as f64 / got.as_raw().len() as f64;
        assert!(mean < 6.0, "ortalama fark {mean}");
    }

    #[test]
    fn lru_keeps_at_most_3_decoded() {
        let (windows, state) = (open_windows(&["main"]), ScanState::default());
        let ids: Vec<u32> = (0..5).map(|_| state.insert(&windows, "main", fake_entry("main")).unwrap().unwrap()).collect();
        for id in &ids {
            state.work_image("main", *id).unwrap();
            assert!(state.cache().decoded.len() <= DECODED_LRU);
        }
        let held: Vec<u32> = state.cache().decoded.iter().map(|(i, _)| *i).collect();
        assert_eq!(held, ids[2..]);
        // Kullanılan kayıt sona geçer: ids[2] okununca ids[3] en eski olur.
        state.work_image("main", ids[2]).unwrap();
        state.work_image("main", ids[0]).unwrap();
        let held: Vec<u32> = state.cache().decoded.iter().map(|(i, _)| *i).collect();
        assert_eq!(held, [ids[4], ids[2], ids[0]]);
    }

    #[test]
    fn preview_encoding_is_jpeg_for_colour_and_png_for_bw() {
        let (windows, state) = (open_windows(&["main"]), ScanState::default());
        let id = state.insert(&windows, "main", fake_entry("main")).unwrap().unwrap();
        let quad = from_quad(&full_quad(40, 30));
        let jpeg = preview_bytes(&state, "main", id, &quad, &ADJ, 400).unwrap();
        assert!(jpeg.starts_with(b"\xff\xd8"));
        let bw = Adjust { color: pdf_core::scan::ColorMode::Bw, ..ADJ };
        assert!(preview_bytes(&state, "main", id, &quad, &bw, 400).unwrap().starts_with(b"\x89PNG"));
    }

    #[test]
    fn insert_during_closing_succeeds() {
        let (windows, state) = (open_windows(&["main", "w2"]), ScanState::default());
        windows.lock().retire("w2", &crate::pending::PendingPaths::new());
        assert_eq!(windows.lock().phase("w2"), Some(Phase::Closing));
        assert!(state.insert(&windows, "w2", fake_entry("w2")).unwrap().is_ok());
    }

    #[test]
    fn insert_after_destroyed_is_refused() {
        let (windows, state) = (open_windows(&["main"]), ScanState::default());
        assert!(windows.destroyed("main", &crate::pending::PendingPaths::new(), |_| {}));
        assert_eq!(state.insert(&windows, "main", fake_entry("main")).err().unwrap().code, "cancelled");
        assert_eq!(state.count("main"), 0);
    }

    #[test]
    fn add_paths_error_releases_ids_inserted_in_that_call() {
        let (windows, state) = (open_windows(&["main"]), ScanState::default());
        let dir = crate::testtmp::dir("scan-partial");
        let paths = [photo_file(&dir, "a.jpg", 60, 40), photo_file(&dir, "b.jpg", 60, 40)];
        let earlier = state.insert(&windows, "main", fake_entry("main")).unwrap().unwrap();
        let pending = crate::pending::PendingPaths::new();
        // İlk fotoğraftan sonra pencere yok olur; ikinci ekleme hata verir.
        let err = add_paths_hooked(&state, &windows, "main", &paths, |_| {
            windows.destroyed("main", &pending, |_| {});
        })
        .err()
        .unwrap();
        assert_eq!(err.code, "cancelled");
        // Yalnız bu çağrıdakiler bırakılır.
        assert_eq!(state.count("main"), 1);
        assert!(state.cache().owned("main", earlier).is_ok());
    }

    #[test]
    fn concurrent_previews_decode_the_work_copy_once() {
        let (windows, state) = (open_windows(&["main"]), ScanState::default());
        let id = state.insert(&windows, "main", fake_entry("main")).unwrap().unwrap();
        let quad = from_quad(&full_quad(40, 30));
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| preview_bytes(&state, "main", id, &quad, &ADJ, 400).unwrap());
            }
        });
        assert_eq!(state.0.decodes.load(Relaxed), 1);
    }

    #[test]
    fn preview_edge_is_clamped_to_400_2400() {
        assert_eq!([0, 399, 400, 1200, 2400, 2401, u32::MAX].map(clamp_edge), [400, 400, 400, 1200, 2400, 2400, 2400]);
    }

    #[test]
    fn insert_into_closed_window_is_refused() {
        let (windows, state) = (open_windows(&["main"]), ScanState::default());
        assert_eq!(state.insert(&windows, "gone", fake_entry("gone")).err().unwrap().code, "cancelled");
        assert_eq!(state.count("gone"), 0);
    }
}
