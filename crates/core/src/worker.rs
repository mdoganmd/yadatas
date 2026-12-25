use crate::document::SizePt;
use crate::drafts::{DraftOp, DraftResult, DraftView};
use crate::edit::PageRef;
use crate::{PageInfo, PageUid};
use crate::fields::{FieldValue, FieldsResult, FormInfo, SetFieldResult};
use crate::error::CoreError;
use crate::marks::{ApplyMarkResult, ImageId, MarkOpView, MarksResult};
use crate::pool::{Job, RenderPool};
use crate::ocr::{OcrBackend, OcrOutcome, OcrPage, OcrPageImage, OcrProgress, ReadConfig, ReadControl, ReadEngines, ReadStatus, ReadTarget, Reader};
use crate::ocr::ContentKey;
use crate::ocr::job::{OcrJob, OcrList, OcrRaster, OcrTarget};
use crate::props::{DocProperties, FontInfo};
use crate::redact::EraseResult;
use crate::produce::{write_compressed_copy, BatchWrite, CompressionEstimate, Hooks, WriteReport, WriteRequest, WriteWarning};
use crate::render::RenderedPage;
use crate::save_options::{CompressLevel, DocPermissions, SaveOptions};
use crate::text::{PageLink, SearchHit, TextLine};
use crate::workspace::{FileStatus, OriginStamp, RecoveryOutcome, SaveOutcome, SaveTarget, SourceInfo, SplitReport, Workspace, BACKUP_LIMIT_BYTES};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;

#[derive(Clone, Debug)]
pub struct DocInfo {
    pub page_count: u32,
    /// Dönüklük uygulanmış, ekrandaki sıraya göre.
    pub pages: Vec<SizePt>,
    pub keys: Vec<String>,
    pub render_keys: Vec<String>,
    pub page_uids: Vec<PageUid>,
    pub signed: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    pub has_marks: bool,
    /// Listedeki taslak sayısı (aynı kaynak sayfasının kopyaları taslakları paylaşır, bir kez sayılır).
    pub drafts: u32,
    /// Silinmiş ama dosyaya yazılmamış yer sayısı.
    pub redacted: u32,
    /// Silme sırasında kaldırılan not, işaret ve form alanı sayısı.
    pub redacted_objects: u32,
    pub encrypted: bool,
    pub user_password_required: bool,
    pub permissions: DocPermissions,
}

struct SharedDocInfo {
    current: DocInfo,
    scan_generation: u64,
}

impl SharedDocInfo {
    fn publish(&mut self, info: DocInfo) {
        if self.current.keys != info.keys || self.current.page_uids != info.page_uids {
            self.scan_generation += 1;
        }
        self.current = info;
    }
}

type Reply<T> = mpsc::Sender<Result<T, CoreError>>;

/// Yazım doğrulaması sürerken işçiden çağrılır (`done`, `total`); yalnız testlerde.
#[cfg(test)]
pub(crate) type VerifyHook = Arc<dyn Fn(usize, usize) + Send + Sync>;

enum Request {
    ScanPage { index: u32, reply: Reply<Option<OcrTarget>> },
    BeginOcr { limit: u64, reply: Reply<u32> },
    RenderOcr { target: OcrTarget, limit: u32, reply: Reply<(OcrTarget, OcrRaster)> },
    WriteOcr { target: OcrTarget, image: OcrPageImage, words: OcrPage, reply: Reply<()> },
    SealOcrSource { source: u32, reply: Reply<()> },
    FinishOcr { outcome: OcrOutcome, discard: bool, reply: Reply<OcrOutcome> },
    WriteCopy { target: PathBuf, cancel: Arc<AtomicBool>, #[cfg(test)] verifying: VerifyHook, reply: Reply<()> },
    ExportText { kind: crate::export_text::TextExport, target: PathBuf, cancel: Arc<AtomicBool>, reply: Reply<bool> },
    ExportMarkdown { image_dir: PathBuf, cancel: Arc<AtomicBool>, reply: Reply<crate::md_export::MdPages> },
    FileStatus { reply: Reply<FileStatus> },
    IsRecovered { reply: Reply<bool> },
    OriginStamp { reply: Reply<Option<OriginStamp>> },
    Reload { reply: Reply<DocInfo> },
    Render { index: u32, scale: f32, generation: u64, screen: bool, preview: bool, reply: Reply<RenderedPage> },
    RenderRef { page: PageRef, uid: Option<PageUid>, scale: f32, reply: Reply<RenderedPage> },
    Find { query: crate::FindQuery, max_hits: usize, reply: Reply<crate::FindResult> },
    Search { needle: String, from: u32, to: u32, max_hits: usize, include_ocr: bool, reply: Reply<Vec<SearchHit>> },
    ReadPages { reply: Reply<Vec<(ContentKey, bool, String)>> },
    ScanList { index: u32, limit: u32, reply: Reply<Option<(ReadTarget, OcrList)>> },
    ClearReadText { reply: Reply<(Vec<String>, u32, bool)> },
    PutReadText { target: ReadTarget, image: OcrPageImage, words: OcrPage, reply: Reply<bool> },
    Links { index: u32, reply: Reply<Vec<PageLink>> },
    PageText { index: u32, include_ocr: bool, reply: Reply<Vec<TextLine>> },
    EditLines { index: u32, reply: Reply<crate::EditLines> },
    EditLine { index: u32, edit: crate::LineEdit, limit: u64, reply: Reply<ApplyMarkResult> },
    Marks { index: u32, reply: Reply<MarksResult> },
    FormInfo { reply: Reply<FormInfo> },
    Fields { index: u32, reply: Reply<FieldsResult> },
    SetField { index: u32, obj: i32, value: FieldValue, expect: Option<(String, u8)>, reply: Reply<SetFieldResult> },
    Drafts { reply: Reply<Vec<DraftView>> },
    ApplyDraft { op: DraftOp, reply: Reply<DraftResult> },
    Erase { limit: u64, confirmed: bool, reply: Reply<EraseResult> },
    ApplyMark { index: u32, op: MarkOpView, limit: u64, reply: Reply<ApplyMarkResult> },
    AddImage { bytes: Vec<u8>, reply: Reply<(ImageId, SizePt)> },
    AddSource { path: PathBuf, password: Option<String>, reply: Reply<SourceInfo> },
    Apply { pages: Vec<PageRef>, uids: Option<Vec<Option<PageUid>>>, reply: Reply<DocInfo> },
    GetPageInfo { reply: Reply<PageInfo> },
    SetPageInfo { info: PageInfo, generation: Option<u64>, reply: Reply<DocInfo> },
    PreviewPageInfo { info: PageInfo, generation: u64, reply: Reply<DocInfo> },
    ClearPageInfoPreview { generation: u64, reply: Reply<DocInfo> },
    Undo { reply: Reply<Option<DocInfo>> },
    Redo { reply: Reply<Option<DocInfo>> },
    Pages { reply: Reply<Vec<PageRef>> },
    BackupBytes { reply: Reply<u64> },
    Write { req: WriteRequest, reply: Reply<WriteReport> },
    WriteRecovery { target: PathBuf, reply: Reply<RecoveryOutcome> },
    Save { target: SaveTarget, limit: u64, clean_metadata: bool, options: SaveOptions, reply: Reply<SaveOutcome> },
    Estimate { level: CompressLevel, cancelled: Arc<AtomicBool>, reply: Reply<crate::workspace::EstimateSnapshot> },
    SaveFlattened { target: PathBuf, clean_metadata: bool, reply: Reply<Vec<WriteWarning>> },
    Extract { pages: Vec<PageRef>, uids: Vec<Option<crate::PageUid>>, dir: PathBuf, base: String, english_names: bool, reply: Reply<(PathBuf, Vec<WriteWarning>)> },
    Split { parts: Vec<Vec<u32>>, dir: PathBuf, base: String, fail_part: Option<usize>, english_names: bool, reply: Reply<SplitReport> },
    PendingMergeError { reply: Reply<Option<CoreError>> },
    SourcePaths { reply: Reply<Vec<PathBuf>> },
    Merge { order: Vec<u32>, target: PathBuf, reply: Reply<Vec<WriteWarning>> },
    Properties { reply: Reply<DocProperties> },
    Fonts { reply: Reply<Vec<FontInfo>> },
}

enum EstimateState {
    Idle,
    Running(u64, Arc<AtomicBool>),
    Closed,
}

#[derive(Default)]
struct OcrLifecycle {
    active: Option<Arc<AtomicBool>>,
    reader: Option<Arc<ReadControl>>,
    closed: bool,
}

struct ActiveOcr<'a> {
    worker: &'a DocWorker,
    finished: bool,
}

impl Drop for ActiveOcr<'_> {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.worker.finish_ocr(OcrOutcome::default());
        }
        self.worker.ocr_lifecycle.lock().unwrap().active = None;
    }
}

/// Belgeleri kendi iş parçacığında tutar; `Document` `Send` olmadığı için dışarı çıkmaz.
pub struct DocWorker {
    info: Arc<Mutex<SharedDocInfo>>,
    path: Arc<Mutex<PathBuf>>,
    backup_limit: AtomicU64,
    /// Yalnızca testler: bu numaralı bölme parçası `Locked` ile başarısız olur (`usize::MAX`: yok).
    split_fail: AtomicUsize,
    generation: Arc<AtomicU64>,
    ocr_lifecycle: Mutex<OcrLifecycle>,
    estimate_state: Mutex<EstimateState>,
    estimate_job: Mutex<()>,
    tx: Option<mpsc::Sender<Request>>,
    thread: Option<JoinHandle<()>>,
}

const _: fn() = || {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<DocWorker>();
};

fn stopped() -> CoreError {
    CoreError::Internal("worker stopped".into())
}

impl DocWorker {
    /// Yeni bir iş parçacığı başlatır; belge o iş parçacığında açılır ve orada yaşar. Çizim ortak havuzda yapılır.
    pub fn spawn(path: PathBuf, password: Option<String>) -> Result<DocWorker, CoreError> {
        Self::spawn_with_pool(path, password, RenderPool::global())
    }

    pub fn spawn_with_pool(path: PathBuf, password: Option<String>, pool: Arc<RenderPool>) -> Result<DocWorker, CoreError> {
        Self::spawn_opening(path, pool, move |path| Workspace::open(path, password))
    }

    pub fn spawn_recovered(copy: PathBuf, original: PathBuf, password: Option<String>, expected: Option<OriginStamp>) -> Result<DocWorker, CoreError> {
        Self::spawn_opening(original, RenderPool::global(), move |path| {
            Workspace::open_recovered(copy, path, password, expected)
        })
    }

    fn spawn_opening(path: PathBuf, pool: Arc<RenderPool>, open: impl FnOnce(PathBuf) -> Result<Workspace, CoreError> + Send + 'static) -> Result<DocWorker, CoreError> {
        let generation = Arc::new(AtomicU64::new(0));
        let (tx, rx) = mpsc::channel::<Request>();
        let (open_tx, open_rx) = mpsc::channel();
        let current = generation.clone();
        let shared = Arc::new(Mutex::new(SharedDocInfo { scan_generation: 0, current: DocInfo { page_count: 0, pages: Vec::new(), keys: Vec::new(), render_keys: Vec::new(), page_uids: Vec::new(), signed: false, can_undo: false, can_redo: false, has_marks: false, drafts: 0, redacted: 0, redacted_objects: 0, encrypted: false, user_password_required: false, permissions: DocPermissions::default() } }));
        let thread_shared = shared.clone();
        let shared_path = Arc::new(Mutex::new(path.clone()));
        let thread_path = shared_path.clone();
        let thread = std::thread::spawn(move || {
            let mut ws = match open(path) {
                Ok(v) => v,
                Err(e) => {
                    let _ = open_tx.send(Err(e));
                    return;
                }
            };
            let shared = thread_shared;
            let shared_path = thread_path;
            let _ = open_tx.send(Ok(ws.info()));
            // Yapışkan bayrak: MuPDF yazı tiplerini belge başına önbelleğe alır; eksik yazı tipi yalnız onu ilk yükleyen işlemde bildirilir.
            let substituted = Arc::new(AtomicBool::new(false));
            let fold = |substituted: &AtomicBool| {
                if crate::fonts::take_missed() {
                    substituted.store(true, Ordering::SeqCst);
                }
            };
            // Yazı tipleri görüntü listesi çıkarılırken burada yüklenir; piksele çevirme havuzdadır.
            let render = |ws: &Workspace, page: Result<PageRef, CoreError>, index: Option<usize>, scale: f32, generation: u64, screen: bool, preview: bool, reply: Reply<RenderedPage>| {
                crate::fonts::take_missed();
                match page.and_then(|r| ws.display_list_at(r, index, scale, screen, preview)) {
                    Ok((list, ctm, downscaled)) => {
                        fold(&substituted);
                        pool.submit(Job { list, ctm, downscaled, generation, current: current.clone(), substituted: substituted.clone(), reply });
                    }
                    Err(e) => {
                        fold(&substituted);
                        let _ = reply.send(Err(e));
                    }
                }
            };
            let mut ocr = None::<OcrJob>;
            for req in rx {
                macro_rules! reject_during_ocr {
                    ($reply:ident) => {
                        if ocr.is_some() {
                            let _ = $reply.send(Err(CoreError::OcrBusy));
                            continue;
                        }
                    };
                }
                match req {
                    Request::ScanPage { index, reply } => {
                        let _ = reply.send(ws.ocr_target(index));
                    }
                    Request::BeginOcr { limit, reply } => {
                        reject_during_ocr!(reply);
                        ws.backup_limit = limit;
                        ocr = Some(OcrJob::default());
                        let _ = reply.send(Ok(ws.list.len() as u32));
                    }
                    Request::RenderOcr { target, limit, reply } => {
                        let _ = reply.send(ws.render_for_ocr(&target, limit).map(|raster| (target, raster)));
                    }
                    Request::WriteOcr { target, image, words, reply } => {
                        let result = ocr.as_mut().ok_or_else(stopped).and_then(|job| job.write(&ws, target, image, &words));
                        let _ = reply.send(result);
                    }
                    Request::SealOcrSource { source, reply } => {
                        let result = ocr.as_mut().ok_or_else(stopped).map(|job| job.seal_source(&ws, source));
                        let _ = reply.send(result);
                    }
                    Request::FinishOcr { mut outcome, discard, reply } => {
                        // Sekme kapanırken sonuç atılacağı için kaynak kopyası yazılmaz.
                        let job = ocr.take();
                        if discard {
                            outcome = OcrOutcome {
                                cancelled: true,
                                ..OcrOutcome::default()
                            };
                        } else if let Some(job) = job {
                            job.finish(&mut ws, &mut outcome);
                            shared.lock().unwrap().publish(ws.info());
                        }
                        let _ = reply.send(Ok(outcome));
                    }
                    Request::WriteCopy { target, cancel, #[cfg(test)] verifying, reply } => {
                        reject_during_ocr!(reply);
                        // Toplu OCR: toplu sıkıştırmayla aynı yayımlama (var olan dosyanın üzerine asla yazılmaz, iptal son denetime kadar geçerli).
                        let mut req = ws.save_request(target, false, SaveOptions::default());
                        req.allow_replace = false;
                        let mut hook = |_done: usize, _total: usize| {
                            #[cfg(test)]
                            verifying(_done, _total);
                        };
                        let mut batch = BatchWrite { before: 0, cancelled: &cancel, check_source: false, verifying: &mut hook };
                        let _ = reply.send(write_compressed_copy(&mut ws, req, &mut batch).map(|_| ()));
                    }
                    Request::ExportText { kind, target, cancel, reply } => {
                        reject_during_ocr!(reply);
                        let _ = reply.send(ws.export_text(kind, &target, &cancel));
                    }
                    Request::ExportMarkdown { image_dir, cancel, reply } => {
                        reject_during_ocr!(reply);
                        let _ = reply.send(ws.export_markdown(&image_dir, &cancel));
                    }
                    Request::FileStatus { reply } => {
                        let _ = reply.send(Ok(ws.file_status()));
                    }
                    Request::IsRecovered { reply } => {
                        let _ = reply.send(Ok(ws.recovered.is_some()));
                    }
                    Request::OriginStamp { reply } => {
                        let _ = reply.send(Ok(ws.origin_stamp()));
                    }
                    Request::Reload { reply } => {
                        reject_during_ocr!(reply);
                        let r = ws.reload();
                        if let Ok(info) = &r {
                            shared.lock().unwrap().publish(info.clone());
                            substituted.store(false, Ordering::SeqCst);
                        }
                        let _ = reply.send(r);
                    }
                    Request::Render { index, scale, generation, screen, preview, reply } => {
                        if generation < current.load(Ordering::SeqCst) {
                            let _ = reply.send(Err(CoreError::Cancelled));
                            continue;
                        }
                        render(&ws, ws.page_ref(index), Some(index as usize), scale, generation, screen, preview, reply);
                    }
                    Request::RenderRef { page, uid, scale, reply } => {
                        let index = uid.and_then(|uid| ws.page_uids.iter().position(|&id| id == uid))
                            .filter(|&i| (ws.list[i].source, ws.list[i].page) == (page.source, page.page));
                        render(&ws, Ok(page), index, scale, u64::MAX, false, true, reply);
                    }
                    Request::Find { query, max_hits, reply } => {
                        let _ = reply.send(ws.find(query, max_hits));
                        fold(&substituted);
                    }
                    Request::Search { needle, from, to, max_hits, include_ocr, reply } => {
                        let _ = reply.send(if include_ocr {
                            ws.search_with_read_text(&needle, from, to, max_hits)
                        } else {
                            ws.search(&needle, from, to, max_hits)
                        });
                        fold(&substituted);
                    }
                    Request::Links { index, reply } => {
                        let _ = reply.send(ws.links(index));
                        fold(&substituted);
                    }
                    Request::PageText { index, include_ocr, reply } => {
                        // Sıra: önce gerçek metin, sonra okunan.
                        let _ = reply.send(ws.page_text(index).map(|mut lines| {
                            if include_ocr {
                                lines.extend(ws.read_lines(index));
                            }
                            lines
                        }));
                    }
                    Request::ReadPages { reply } => {
                        // Anahtar adları aynı ana aittir: paylaşılan bilgi bu iş parçacığında yayımlanır.
                        let names = shared.lock().unwrap().current.keys.clone();
                        let _ = reply.send(Ok(ws.read_pages().into_iter().zip(names).map(|((key, read), name)| (key, read, name)).collect()));
                    }
                    Request::ScanList { index, limit, reply } => {
                        let _ = reply.send(ws.scan_for_read(index).and_then(|target| {
                            target.map(|target| ws.ocr_list(&target.target, limit).map(|list| (target, list))).transpose()
                        }));
                        // Yazı tipi ilk kez burada yüklenmiş olabilir.
                        fold(&substituted);
                    }
                    Request::ClearReadText { reply } => {
                        // Adlar silmeyle aynı ana aittir.
                        let names = shared.lock().unwrap().current.keys.clone();
                        let (held, any) = ws.clear_read_text();
                        let total = held.len() as u32;
                        let mut keys: Vec<String> = Vec::new();
                        for (name, held) in names.into_iter().zip(held) {
                            if held && !keys.contains(&name) {
                                keys.push(name);
                            }
                        }
                        let _ = reply.send(Ok((keys, total, any)));
                    }
                    Request::PutReadText { target, image, words, reply } => {
                        let _ = reply.send(ws.put_read_text(target, &image, &words));
                    }
                    Request::EditLines { index, reply } => {
                        let _ = reply.send(ws.edit_lines(index));
                    }
                    Request::EditLine { index, edit, limit, reply } => {
                        reject_during_ocr!(reply);
                        ws.backup_limit = limit;
                        let result = ws.edit_line(index, edit);
                        if let Ok(applied) = &result {
                            shared.lock().unwrap().publish(applied.info.clone());
                        }
                        let _ = reply.send(result);
                    }
                    Request::Marks { index, reply } => {
                        let _ = reply.send(ws.marks(index));
                    }
                    Request::Drafts { reply } => {
                        let _ = reply.send(Ok(ws.drafts()));
                    }
                    Request::ApplyDraft { op, reply } => {
                        reject_during_ocr!(reply);
                        let result = ws.apply_draft(op);
                        if let Ok(applied) = &result {
                            shared.lock().unwrap().publish(applied.info.clone());
                        }
                        let _ = reply.send(result);
                    }
                    Request::Erase { limit, confirmed, reply } => {
                        reject_during_ocr!(reply);
                        ws.backup_limit = limit;
                        let result = if confirmed { ws.erase_confirmed() } else { ws.erase() };
                        if let Ok(erased) = &result {
                            shared.lock().unwrap().publish(erased.info.clone());
                        }
                        let _ = reply.send(result);
                    }
                    Request::ApplyMark { index, op, limit, reply } => {
                        reject_during_ocr!(reply);
                        ws.backup_limit = limit;
                        let result = ws.apply_mark(index, op);
                        if let Ok(applied) = &result {
                            shared.lock().unwrap().publish(applied.info.clone());
                        }
                        let _ = reply.send(result);
                    }
                    Request::FormInfo { reply } => {
                        let _ = reply.send(Ok(ws.form_info()));
                    }
                    Request::Fields { index, reply } => {
                        let _ = reply.send(ws.fields(index));
                    }
                    Request::SetField { index, obj, value, expect, reply } => {
                        reject_during_ocr!(reply);
                        let result = ws.set_field_expect(index, obj, value, expect.as_ref().map(|(n, c)| (n.as_str(), *c)));
                        if let Ok(applied) = &result {
                            shared.lock().unwrap().publish(applied.info.clone());
                        }
                        let _ = reply.send(result);
                    }
                    Request::AddImage { bytes, reply } => {
                        reject_during_ocr!(reply);
                        let _ = reply.send(ws.add_image(bytes));
                    }
                    Request::AddSource { path, password, reply } => {
                        reject_during_ocr!(reply);
                        let _ = reply.send(ws.add_source(path, password));
                    }
                    Request::Apply { pages, uids, reply } => {
                        reject_during_ocr!(reply);
                        // Paylaşılan bilgi yanıttan önce, bu iş parçacığında güncellenir: eşzamanlı çağrılar sırayı bozamaz.
                        let r = match uids {
                            Some(uids) => ws.apply_with_uids(pages, uids),
                            None => ws.apply(pages),
                        };
                        if let Ok(i) = &r {
                            shared.lock().unwrap().publish(i.clone());
                        }
                        let _ = reply.send(r);
                    }
                    Request::GetPageInfo { reply } => {
                        let _ = reply.send(Ok(ws.page_info().clone()));
                    }
                    Request::SetPageInfo { info, generation, reply } => {
                        reject_during_ocr!(reply);
                        let r = match generation {
                            Some(generation) => ws.set_page_info_at(info, Some(generation)),
                            None => ws.set_page_info(info),
                        }.map(|()| ws.info());
                        if let Ok(info) = &r {
                            shared.lock().unwrap().publish(info.clone());
                        }
                        let _ = reply.send(r);
                    }
                    Request::PreviewPageInfo { info, generation, reply } => {
                        reject_during_ocr!(reply);
                        let r = ws.set_page_info_preview(info, generation).map(|()| ws.info());
                        if let Ok(info) = &r {
                            shared.lock().unwrap().publish(info.clone());
                        }
                        let _ = reply.send(r);
                    }
                    Request::ClearPageInfoPreview { generation, reply } => {
                        ws.clear_page_info_preview(generation);
                        let info = ws.info();
                        shared.lock().unwrap().publish(info.clone());
                        let _ = reply.send(Ok(info));
                    }
                    Request::Undo { reply } => {
                        reject_during_ocr!(reply);
                        let r = ws.undo();
                        if let Some(i) = &r {
                            shared.lock().unwrap().publish(i.clone());
                        }
                        let _ = reply.send(Ok(r));
                    }
                    Request::Redo { reply } => {
                        reject_during_ocr!(reply);
                        let r = ws.redo();
                        if let Some(i) = &r {
                            shared.lock().unwrap().publish(i.clone());
                        }
                        let _ = reply.send(Ok(r));
                    }
                    Request::Pages { reply } => {
                        let _ = reply.send(Ok(ws.list().to_vec()));
                    }
                    Request::BackupBytes { reply } => {
                        let _ = reply.send(Ok(ws.backup_bytes()));
                    }
                    Request::Write { req, reply } => {
                        reject_during_ocr!(reply);
                        let r = ws.write(req);
                        // Hedef kaynak 0 ise çalışma alanı yeni dosyaya geçmiş olabilir.
                        if r.is_ok() {
                            shared.lock().unwrap().publish(ws.info());
                        }
                        let _ = reply.send(r);
                    }
                    Request::WriteRecovery { target, reply } => {
                        // Yalnız işlenmiş durumu okur; OCR'ın hazırlık kopyalarına dokunmaz.
                        let _ = reply.send(ws.write_recovery(&target));
                    }
                    Request::Save { target, limit, clean_metadata, options, reply } => {
                        reject_during_ocr!(reply);
                        let r = ws.save(target, limit, &Hooks::default(), clean_metadata, options);
                        // Hata yolunda da geçmiş temizlenmiş olabilir.
                        shared.lock().unwrap().publish(ws.info());
                        *shared_path.lock().unwrap() = ws.path().to_path_buf();
                        let _ = reply.send(r);
                    }
                    Request::Estimate { level, cancelled, reply } => {
                        let _ = reply.send(crate::produce::check_estimate(Some(&cancelled)).map(|()| ws.estimate_snapshot(level)));
                    }
                    Request::SaveFlattened { target, clean_metadata, reply } => {
                        reject_during_ocr!(reply);
                        let _ = reply.send(ws.save_flattened(target, clean_metadata));
                    }
                    Request::Extract { pages, uids, dir, base, english_names, reply } => {
                        reject_during_ocr!(reply);
                        let _ = reply.send(ws.extract_with_uids(pages, &uids, &dir, &base, english_names));
                    }
                    Request::Split { parts, dir, base, fail_part, english_names, reply } => {
                        reject_during_ocr!(reply);
                        let _ = reply.send(Ok(ws.split_named(parts, &dir, &base, fail_part, english_names)));
                    }
                    Request::PendingMergeError { reply } => {
                        let _ = reply.send(Ok(ws.pending_merge_error()));
                    }
                    Request::SourcePaths { reply } => {
                        let _ = reply.send(Ok(ws.source_paths()));
                    }
                    Request::Merge { order, target, reply } => {
                        reject_during_ocr!(reply);
                        let _ = reply.send(ws.merge(order, target));
                    }
                    Request::Properties { reply } => {
                        let _ = reply.send(crate::props::properties(&ws));
                    }
                    Request::Fonts { reply } => {
                        let _ = reply.send(crate::props::fonts(&ws));
                    }
                }
            }
        });
        let info = match open_rx.recv() {
            Ok(Ok(info)) => info,
            Ok(Err(e)) => {
                let _ = thread.join();
                return Err(e);
            }
            Err(_) => return Err(stopped()),
        };
        shared.lock().unwrap().publish(info);
        Ok(DocWorker { info: shared, path: shared_path, backup_limit: AtomicU64::new(BACKUP_LIMIT_BYTES), split_fail: AtomicUsize::new(usize::MAX), generation, ocr_lifecycle: Mutex::default(), estimate_state: Mutex::new(EstimateState::Idle), estimate_job: Mutex::new(()), tx: Some(tx), thread: Some(thread) })
    }

    /// Son `apply`/`undo`/`redo` sonrası güncel bilgi.
    pub fn info(&self) -> DocInfo {
        self.info.lock().unwrap().current.clone()
    }

    fn call<T>(&self, make: impl FnOnce(Reply<T>) -> Request) -> Result<T, CoreError> {
        let (reply, rx) = mpsc::channel();
        self.tx.as_ref().ok_or_else(stopped)?.send(make(reply)).map_err(|_| stopped())?;
        rx.recv().map_err(|_| stopped())?
    }

    /// Engelleyen çağrı; eski nesil çizim başlamadan `Cancelled` döner. `index` ekrandaki sayfa numarasıdır.
    pub fn render(&self, index: u32, scale: f32, generation: u64) -> Result<RenderedPage, CoreError> {
        self.render_as(index, scale, generation, false, false)
    }

    /// Ekran çizimi: `render` gibi, ama not simgeleri çizilmez (arayüz sabit boyda rozet koyar).
    pub fn render_screen(&self, index: u32, scale: f32, generation: u64) -> Result<RenderedPage, CoreError> {
        self.render_as(index, scale, generation, true, true)
    }

    pub fn render_thumbnail(&self, index: u32, scale: f32, generation: u64) -> Result<RenderedPage, CoreError> {
        self.render_as(index, scale, generation, false, true)
    }

    fn render_as(&self, index: u32, scale: f32, generation: u64, screen: bool, preview: bool) -> Result<RenderedPage, CoreError> {
        if generation < self.generation.load(Ordering::SeqCst) {
            return Err(CoreError::Cancelled);
        }
        self.call(|reply| Request::Render { index, scale, generation, screen, preview, reply })
    }

    /// Taslak ekranı küçük resimleri için; sayfa listesine bakmaz, nesil iptali yoktur.
    pub fn render_ref(&self, page: PageRef, scale: f32) -> Result<RenderedPage, CoreError> {
        self.render_ref_with_uid(page, None, scale)
    }

    pub fn render_ref_with_uid(&self, page: PageRef, uid: Option<PageUid>, scale: f32) -> Result<RenderedPage, CoreError> {
        self.call(|reply| Request::RenderRef { page, uid, scale, reply })
    }

    pub fn has_scanned_pages(&self) -> Result<bool, CoreError> {
        Ok(!self.scan_all(true)?.is_empty())
    }

    pub fn scanned_pages(&self) -> Result<Vec<u32>, CoreError> {
        self.scan_all(false)
    }

    /// Tarama sırasında sayfa listesi ya da kaynak değişirse (OCR bitişi dahil) `Cancelled` döner;
    /// Task 7 arayüzü bunu hata değil "yeniden sor" saymalıdır.
    fn scan_all(&self, first_only: bool) -> Result<Vec<u32>, CoreError> {
        self.scan_all_with(first_only, |index| self.scan_page(index))
    }

    fn scan_all_with(
        &self,
        first_only: bool,
        mut scan: impl FnMut(u32) -> Result<Option<OcrTarget>, CoreError>,
    ) -> Result<Vec<u32>, CoreError> {
        let (count, generation) = {
            let info = self.info.lock().unwrap();
            (info.current.page_count, info.scan_generation)
        };
        let check_generation = || {
            if self.ocr_lifecycle.lock().unwrap().closed
                || self.info.lock().unwrap().scan_generation != generation
            {
                return Err(CoreError::Cancelled);
            }
            Ok(())
        };
        let mut pages = Vec::new();
        check_generation()?;
        for index in 0..count {
            let target = scan(index);
            check_generation()?;
            if target?.is_some() {
                pages.push(index);
                if first_only {
                    break;
                }
            }
        }
        Ok(pages)
    }

    fn scan_page(&self, index: u32) -> Result<Option<OcrTarget>, CoreError> {
        // Her sayfa ayrı istek: sıraya giren çizimler önce karşılanabilir.
        self.call(|reply| Request::ScanPage { index, reply })
    }

    /// Tanıma çağıranın iş parçacığında, belgeye erişim işçi kuyruğunda yürür.
    pub fn run_ocr(
        &self, backend: &dyn OcrBackend, cancel: Arc<AtomicBool>,
        mut progress: impl FnMut(OcrProgress),
    ) -> Result<OcrOutcome, CoreError> {
        {
            let mut lifecycle = self.ocr_lifecycle.lock().unwrap();
            if lifecycle.closed {
                return Err(CoreError::Cancelled);
            }
            if lifecycle.active.is_some() {
                return Err(CoreError::OcrBusy);
            }
            lifecycle.active = Some(Arc::clone(&cancel));
        }
        let mut active = ActiveOcr { worker: self, finished: false };
        let cancelled = || cancel.load(Ordering::Relaxed);
        let mut outcome = OcrOutcome::default();
        // Sınıflandırma sürerken toplam bilinmez: `total == 0` "hazırlanıyor" demektir.
        progress(OcrProgress { done: 0, total: 0 });
        let count = self.call(|reply| Request::BeginOcr { limit: self.backup_limit.load(Ordering::SeqCst), reply })?;
        let mut seen = std::collections::HashSet::new();
        let mut targets = Vec::new();
        for index in 0..count {
            if cancelled() {
                break;
            }
            match self.scan_page(index) {
                Ok(Some(target)) if seen.insert((target.page.source, target.page.page)) => targets.push(target),
                Ok(_) => {}
                Err(_) => outcome.failed += 1,
            }
        }
        outcome.total = targets.len() as u32 + outcome.failed;
        let already_done = outcome.failed;
        if !cancelled() {
            progress(OcrProgress { done: already_done, total: outcome.total });
        }
        let limit = backend.max_dimension();
        let mut written_sources = std::collections::BTreeSet::new();
        let count = targets.len();
        for (offset, target) in targets.into_iter().enumerate() {
            if cancelled() {
                break;
            }
            let source = target.page.source;
            let result = self.call(|reply| Request::RenderOcr { target, limit, reply }).and_then(|(target, raster)| {
                if cancelled() {
                    return Err(CoreError::Cancelled);
                }
                let words = backend.recognize(&raster.pixels, raster.image.width, raster.image.height, &cancel);
                if cancelled() {
                    return Err(CoreError::Cancelled);
                }
                let words = words?;
                self.call(|reply| Request::WriteOcr { target, image: raster.image, words, reply })
            });
            match result {
                Err(CoreError::Cancelled) if cancelled() => break,
                // Motor tükendi: kalan sayfalar istenmez. Hiç sayfa tanınmadıysa belge değişmeden hata döner.
                Err(CoreError::OcrUnavailable) => {
                    if written_sources.is_empty() {
                        return Err(CoreError::OcrUnavailable);
                    }
                    outcome.failed += (count - offset) as u32;
                    break;
                }
                Err(_) => outcome.failed += 1,
                Ok(()) => {
                    written_sources.insert(source);
                }
            }
            progress(OcrProgress { done: already_done + offset as u32 + 1, total: outcome.total });
        }
        for source in written_sources {
            if self.ocr_lifecycle.lock().unwrap().closed {
                break;
            }
            self.call(|reply| Request::SealOcrSource { source, reply })?;
        }
        outcome.cancelled = cancelled();
        let result = self.finish_ocr(outcome);
        active.finished = true;
        result
    }

    fn finish_ocr(&self, outcome: OcrOutcome) -> Result<OcrOutcome, CoreError> {
        let discard = self.ocr_lifecycle.lock().unwrap().closed;
        self.call(|reply| Request::FinishOcr { outcome, discard, reply })
    }

    pub fn close_ocr(&self) {
        let mut lifecycle = self.ocr_lifecycle.lock().unwrap_or_else(|e| e.into_inner());
        lifecycle.closed = true;
        if let Some(cancel) = &lifecycle.active {
            cancel.store(true, Ordering::Relaxed);
        }
        if let Some(reader) = &lifecycle.reader {
            reader.close();
        }
    }

    /// Belgenin arka plan okuyucusunu başlatır. Okuyucu işçiyi yalnız `Weak` tutar; `close_ocr` onu durdurur.
    pub fn start_reader(self: &Arc<Self>, config: ReadConfig, paused: bool, engines: ReadEngines, sink: impl Fn(ReadStatus) + Send + 'static) -> Reader {
        let control = Arc::new(ReadControl::new(config, paused));
        let mut thread = std::sync::Weak::new();
        let mut lifecycle = self.ocr_lifecycle.lock().unwrap();
        if lifecycle.closed {
            control.close();
        } else {
            if let Some(old) = lifecycle.reader.replace(control.clone()) {
                old.close();
            }
            thread = crate::ocr::spawn_reader(Arc::downgrade(self), control.clone(), config, engines, Box::new(sink));
        }
        Reader(control, thread)
    }

    /// [from, to) ekran aralığı sayfa sayısına kırpılır; toplam eşleşme max_hits'te durur. Nesil iptali uygulanmaz.
    pub fn search(&self, needle: &str, from: u32, to: u32, max_hits: usize) -> Result<Vec<SearchHit>, CoreError> {
        self.search_with(needle, from, to, max_hits, false)
    }

    /// `include_ocr`: arka planda okunan metin de aranır. Yalnız arayüzün araması açar.
    pub fn search_with(&self, needle: &str, from: u32, to: u32, max_hits: usize, include_ocr: bool) -> Result<Vec<SearchHit>, CoreError> {
        self.call(|reply| Request::Search { needle: needle.to_owned(), from, to, max_hits, include_ocr, reply })
    }

    /// Türkçe katlamalı metin ya da kalıp; `max_hits` aşılırsa kesilir (varsayılan `FIND_MAX_HITS`).
    pub fn find(&self, query: crate::FindQuery, max_hits: usize) -> Result<crate::FindResult, CoreError> {
        self.call(|reply| Request::Find { query, max_hits, reply })
    }

    pub fn links(&self, index: u32) -> Result<Vec<PageLink>, CoreError> {
        self.call(|reply| Request::Links { index, reply })
    }

    pub fn page_text(&self, index: u32) -> Result<Vec<TextLine>, CoreError> {
        self.page_text_with(index, false)
    }

    /// `include_ocr`: arka planda okunan metin de eklenir. Yalnız görüntüleyici açar.
    pub fn page_text_with(&self, index: u32, include_ocr: bool) -> Result<Vec<TextLine>, CoreError> {
        self.call(|reply| Request::PageText { index, include_ocr, reply })
    }

    pub(crate) fn read_pages(&self) -> Result<Vec<(ContentKey, bool, String)>, CoreError> {
        self.call(|reply| Request::ReadPages { reply })
    }

    /// Sayfa taranmışsa okunacak hedef ve `limit` boyunda çizim listesi.
    pub(crate) fn scan_list(&self, index: u32, limit: u32) -> Result<Option<(ReadTarget, OcrList)>, CoreError> {
        self.call(|reply| Request::ScanList { index, limit, reply })
    }

    /// Depoyu boşaltır: listede metni olan sayfaların anahtarları, sayfa sayısı ve depoda metin olup olmadığı.
    pub(crate) fn clear_read_text(&self) -> Result<(Vec<String>, u32, bool), CoreError> {
        self.call(|reply| Request::ClearReadText { reply })
    }

    /// Okunan sayfayı depoya koyar; sayfanın içeriği bu arada değiştiyse atılır.
    pub(crate) fn put_read_text(&self, target: ReadTarget, image: OcrPageImage, words: OcrPage) -> Result<bool, CoreError> {
        self.call(|reply| Request::PutReadText { target, image, words, reply })
    }

    pub fn edit_lines(&self, index: u32) -> Result<crate::EditLines, CoreError> {
        self.call(|reply| Request::EditLines { index, reply })
    }

    pub fn edit_line(&self, index: u32, edit: crate::LineEdit) -> Result<ApplyMarkResult, CoreError> {
        let limit = self.backup_limit.load(Ordering::SeqCst);
        self.call(|reply| Request::EditLine { index, edit, limit, reply })
    }

    pub fn marks(&self, index: u32) -> Result<MarksResult, CoreError> {
        self.call(|reply| Request::Marks { index, reply })
    }

    pub fn drafts(&self) -> Result<Vec<DraftView>, CoreError> {
        self.call(|reply| Request::Drafts { reply })
    }

    pub fn apply_draft(&self, op: DraftOp) -> Result<DraftResult, CoreError> {
        self.call(|reply| Request::ApplyDraft { op, reply })
    }

    pub fn erase(&self) -> Result<EraseResult, CoreError> {
        self.erase_with_confirmation(false)
    }

    pub fn erase_with_confirmation(&self, confirmed: bool) -> Result<EraseResult, CoreError> {
        let limit = self.backup_limit.load(Ordering::SeqCst);
        self.call(|reply| Request::Erase { limit, confirmed, reply })
    }

    pub fn apply_mark(&self, index: u32, op: MarkOpView) -> Result<ApplyMarkResult, CoreError> {
        let limit = self.backup_limit.load(Ordering::SeqCst);
        self.call(|reply| Request::ApplyMark { index, op, limit, reply })
    }

    pub fn form_info(&self) -> Result<FormInfo, CoreError> {
        self.call(|reply| Request::FormInfo { reply })
    }

    pub fn fields(&self, index: u32) -> Result<FieldsResult, CoreError> {
        self.call(|reply| Request::Fields { index, reply })
    }

    pub fn set_field(&self, index: u32, obj: i32, value: FieldValue) -> Result<SetFieldResult, CoreError> {
        self.call(|reply| Request::SetField { index, obj, value, expect: None, reply })
    }

    /// Nesne numarası eskimişse (kayıt yeniden numaralamış olabilir) yanlış alana yazmamak için tam ad ve tür sınıfı da doğrulanır.
    pub fn set_field_expect(&self, index: u32, obj: i32, value: FieldValue, name: String, kind: &str) -> Result<SetFieldResult, CoreError> {
        let class = crate::fields::class_of_name(kind).ok_or(CoreError::FieldNotFound)?;
        self.call(|reply| Request::SetField { index, obj, value, expect: Some((name, class)), reply })
    }

    pub fn add_image(&self, bytes: Vec<u8>) -> Result<(ImageId, SizePt), CoreError> {
        self.call(|reply| Request::AddImage { bytes, reply })
    }

    pub fn set_generation(&self, generation: u64) {
        self.generation.fetch_max(generation, Ordering::SeqCst);
    }

    pub fn add_source(&self, path: PathBuf, password: Option<String>) -> Result<SourceInfo, CoreError> {
        self.call(|reply| Request::AddSource { path, password, reply })
    }

    pub fn apply(&self, pages: Vec<PageRef>) -> Result<DocInfo, CoreError> {
        self.call(|reply| Request::Apply { pages, uids: None, reply })
    }

    pub fn apply_with_uids(&self, pages: Vec<PageRef>, uids: Vec<Option<PageUid>>) -> Result<DocInfo, CoreError> {
        self.call(|reply| Request::Apply { pages, uids: Some(uids), reply })
    }

    pub fn page_info(&self) -> Result<PageInfo, CoreError> {
        self.call(|reply| Request::GetPageInfo { reply })
    }

    pub fn set_page_info(&self, info: PageInfo) -> Result<DocInfo, CoreError> {
        self.set_page_info_at(info, None)
    }

    pub fn set_page_info_at(&self, info: PageInfo, generation: Option<u64>) -> Result<DocInfo, CoreError> {
        self.call(|reply| Request::SetPageInfo { info, generation, reply })
    }

    pub fn set_page_info_preview(&self, info: PageInfo, generation: u64) -> Result<DocInfo, CoreError> {
        self.call(|reply| Request::PreviewPageInfo { info, generation, reply })
    }

    pub fn clear_page_info_preview(&self, generation: u64) -> Result<DocInfo, CoreError> {
        self.call(|reply| Request::ClearPageInfoPreview { generation, reply })
    }

    pub fn undo(&self) -> Result<Option<DocInfo>, CoreError> {
        self.call(|reply| Request::Undo { reply })
    }

    pub fn redo(&self) -> Result<Option<DocInfo>, CoreError> {
        self.call(|reply| Request::Redo { reply })
    }

    pub fn file_status(&self) -> Result<FileStatus, CoreError> {
        self.call(|reply| Request::FileStatus { reply })
    }

    pub fn is_recovered(&self) -> bool {
        self.call(|reply| Request::IsRecovered { reply }).unwrap_or(false)
    }

    pub fn origin_stamp(&self) -> Option<OriginStamp> {
        self.call(|reply| Request::OriginStamp { reply }).ok().flatten()
    }

    pub fn reload(&self) -> Result<DocInfo, CoreError> {
        self.call(|reply| Request::Reload { reply })
    }

    pub fn pages(&self) -> Result<Vec<PageRef>, CoreError> {
        self.call(|reply| Request::Pages { reply })
    }

    /// Geçerli dosyanın yolu (Kaydet sonrası yeni dosya).
    pub fn path(&self) -> PathBuf {
        self.path.lock().unwrap().clone()
    }

    #[doc(hidden)]
    pub fn backup_bytes_for_tests(&self) -> u64 {
        self.call(|reply| Request::BackupBytes { reply }).unwrap_or(0)
    }

    #[doc(hidden)]
    pub fn set_backup_limit_for_tests(&self, bytes: u64) {
        self.backup_limit.store(bytes, Ordering::SeqCst);
    }

    #[doc(hidden)]
    pub fn set_split_failure_for_tests(&self, part: Option<usize>) {
        self.split_fail.store(part.unwrap_or(usize::MAX), Ordering::SeqCst);
    }

    /// Geçerli sayfa listesini kaydeder; kaydedilen dosya yeni kaynak olur, geri alma eski kaynaklara döner.
    pub fn save(&self, target: SaveTarget) -> Result<SaveOutcome, CoreError> {
        self.save_cleaning(target, false)
    }

    /// `save`; `clean_metadata`: trailer `/Info` ve bütün XMP üst verisi dosyaya yazılmaz (Uygula kartındaki kutucuk).
    pub fn save_cleaning(&self, target: SaveTarget, clean_metadata: bool) -> Result<SaveOutcome, CoreError> {
        self.save_with_options(target, clean_metadata, SaveOptions::default())
    }

    pub fn save_with_options(&self, target: SaveTarget, clean_metadata: bool, options: SaveOptions) -> Result<SaveOutcome, CoreError> {
        let limit = self.backup_limit.load(Ordering::SeqCst);
        self.call(|reply| Request::Save { target, limit, clean_metadata, options, reply })
    }

    pub fn estimate_size(&self, level: CompressLevel) -> Result<u64, CoreError> {
        self.estimate_size_request(level, 0).map(|result| result.bytes)
    }

    pub fn estimate_size_request(&self, level: CompressLevel, request_id: u64) -> Result<CompressionEstimate, CoreError> {
        self.estimate_size_with(level, request_id, crate::workspace::EstimateSnapshot::run)
    }

    pub fn cancel_estimate(&self, request_id: u64) {
        match &*self.estimate_state.lock().unwrap() {
            EstimateState::Running(id, cancelled) if *id == request_id => cancelled.store(true, Ordering::Relaxed),
            _ => {}
        }
    }

    pub fn close_estimates(&self) {
        let mut state = self.estimate_state.lock().unwrap();
        if let EstimateState::Running(_, cancelled) = std::mem::replace(&mut *state, EstimateState::Closed) {
            cancelled.store(true, Ordering::Relaxed);
        }
    }

    fn estimate_size_with(
        &self,
        level: CompressLevel,
        request_id: u64,
        run: impl FnOnce(crate::workspace::EstimateSnapshot, &AtomicBool) -> Result<CompressionEstimate, CoreError>,
    ) -> Result<CompressionEstimate, CoreError> {
        let cancelled = Arc::new(AtomicBool::new(false));
        {
            let mut state = self.estimate_state.lock().unwrap();
            match &*state {
                EstimateState::Closed => return Err(CoreError::Cancelled),
                EstimateState::Running(_, previous) => previous.store(true, Ordering::Relaxed),
                EstimateState::Idle => {}
            }
            *state = EstimateState::Running(request_id, cancelled.clone());
        }
        // Eski iş çıkmadan yeni bir MuPDF denemesi başlamasın.
        let _job = self.estimate_job.lock().unwrap();
        let result = crate::produce::check_estimate(Some(&cancelled))
            .and_then(|()| self.call(|reply| Request::Estimate { level, cancelled: cancelled.clone(), reply }))
            .and_then(|snapshot| run(snapshot, &cancelled));
        let mut latest = self.estimate_state.lock().unwrap();
        if matches!(&*latest, EstimateState::Running(_, flag) if Arc::ptr_eq(flag, &cancelled)) {
            *latest = EstimateState::Idle;
        }
        crate::produce::check_estimate(Some(&cancelled))?;
        result
    }

    /// Formu sabitleyerek yeni bir dosyaya yazar (açık dosyanın üzerine yazılmaz); çalışma alanı ve geçmiş değişmez.
    pub fn save_flattened(&self, target: PathBuf, clean_metadata: bool) -> Result<Vec<WriteWarning>, CoreError> {
        self.call(|reply| Request::SaveFlattened { target, clean_metadata, reply })
    }

    /// Seçili sayfaları şifresiz, çakışmayan adlı yeni bir dosyaya yazar.
    pub fn extract(&self, pages: Vec<PageRef>, dir: PathBuf, base: String) -> Result<(PathBuf, Vec<WriteWarning>), CoreError> {
        self.extract_with_uids(pages, Vec::new(), dir, base)
    }

    pub fn extract_with_uids(&self, pages: Vec<PageRef>, uids: Vec<Option<crate::PageUid>>, dir: PathBuf, base: String) -> Result<(PathBuf, Vec<WriteWarning>), CoreError> {
        self.extract_named(pages, uids, dir, base, false)
    }

    pub fn extract_named(&self, pages: Vec<PageRef>, uids: Vec<Option<crate::PageUid>>, dir: PathBuf, base: String, english_names: bool) -> Result<(PathBuf, Vec<WriteWarning>), CoreError> {
        self.call(|reply| Request::Extract { pages, uids, dir, base, english_names, reply })
    }

    /// `parts`: 0 tabanlı sayfa numaraları. İlk hatada durur, yazılanlar kalır.
    pub fn split(&self, parts: Vec<Vec<u32>>, dir: PathBuf, base: String) -> SplitReport {
        self.split_named(parts, dir, base, false)
    }

    pub fn split_named(&self, parts: Vec<Vec<u32>>, dir: PathBuf, base: String, english_names: bool) -> SplitReport {
        let f = self.split_fail.load(Ordering::SeqCst);
        let fail_part = (f != usize::MAX).then_some(f);
        self.call(|reply| Request::Split { parts, dir, base, fail_part, english_names, reply })
            .unwrap_or_else(|e| SplitReport { written: Vec::new(), failed: Some((0, e)), warnings: Vec::new() })
    }

    /// İşçi kuyruğunda yanıtlanır: önceden kuyruğa girmiş bir Sil sonuçlanmış olur.
    pub fn has_unsaved_erasures(&self) -> Result<bool, CoreError> {
        Ok(self.pending_merge_error()?.is_some())
    }

    pub fn pending_merge_error(&self) -> Result<Option<CoreError>, CoreError> {
        self.call(|reply| Request::PendingMergeError { reply })
    }

    /// Kaynak sırasıyla dosya yolları (Birleştir'in `order` dizinleri).
    pub fn source_paths(&self) -> Result<Vec<PathBuf>, CoreError> {
        self.call(|reply| Request::SourcePaths { reply })
    }

    /// Kaynakların bütün sayfalarını `order` sırasıyla yeni bir dosyada birleştirir.
    pub fn merge(&self, order: Vec<u32>, target: PathBuf) -> Result<Vec<WriteWarning>, CoreError> {
        self.call(|reply| Request::Merge { order, target, reply })
    }

    /// Geçerli dosyanın (Kaydet sonrası yeni dosyanın) belge özellikleri.
    pub fn properties(&self) -> Result<DocProperties, CoreError> {
        self.call(|reply| Request::Properties { reply })
    }

    /// Sayfalarda kullanılan yazı tipleri; (ad, tür) çiftine göre tekil, ada göre sıralı.
    pub fn fonts(&self) -> Result<Vec<FontInfo>, CoreError> {
        self.call(|reply| Request::Fonts { reply })
    }

    /// Sayfa listesini yeni bir PDF'e yazar, doğrular ve hedefin yerine koyar; hedef hata durumunda değişmez.
    pub fn write(&self, req: WriteRequest) -> Result<WriteReport, CoreError> {
        self.call(|reply| Request::Write { req, reply })
    }

    /// Belgenin geçerli durumunu yeni bir dosyaya yazar; var olan dosya `TargetExists`, yayımlamadan önce iptal `Cancelled` verir.
    pub(crate) fn write_copy(&self, target: PathBuf, cancel: Arc<AtomicBool>, #[cfg(test)] verifying: VerifyHook) -> Result<(), CoreError> {
        self.call(|reply| Request::WriteCopy { target, cancel, #[cfg(test)] verifying, reply })
    }

    /// Belgenin geçerli durumunu (bellekteki OCR dahil) Word ya da metin olarak `target` dosyasına yazar; yayımlama çağıranındır. Dönen değer: çıktıda metin ya da resim var mı.
    pub(crate) fn export_text(&self, kind: crate::export_text::TextExport, target: PathBuf, cancel: Arc<AtomicBool>) -> Result<bool, CoreError> {
        self.call(|reply| Request::ExportText { kind, target, cancel, reply })
    }

    /// Sayfaları Markdown ara modeline çevirir; resimler `image_dir` içine yazılır (yayımlama çağıranındır).
    pub(crate) fn export_markdown(&self, image_dir: PathBuf, cancel: Arc<AtomicBool>) -> Result<crate::md_export::MdPages, CoreError> {
        self.call(|reply| Request::ExportMarkdown { image_dir, cancel, reply })
    }

    pub fn write_recovery(&self, target: PathBuf) -> Result<RecoveryOutcome, CoreError> {
        self.call(|reply| Request::WriteRecovery { target, reply })
    }
}

// Yolu/içeriği sızdırmaz; `Result<_, _>::unwrap_err` gibi çağrılar için gerekir.
impl std::fmt::Debug for DocWorker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DocWorker").field("page_count", &self.info().page_count).finish()
    }
}

impl Drop for DocWorker {
    fn drop(&mut self) {
        self.close_ocr();
        self.tx = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_discards_results_when_pages_change() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/report.pdf");
        let worker = DocWorker::spawn(path, None).unwrap();
        let mut pages = worker.pages().unwrap();
        pages.remove(0);
        let mut pages = Some(pages);
        let result = worker.scan_all_with(false, |index| {
            let target = worker.scan_page(index)?;
            if let Some(pages) = pages.take() {
                worker.apply(pages)?;
            }
            Ok(target)
        });
        assert_eq!(result, Err(CoreError::Cancelled));
    }

    #[test]
    fn estimate_superseded_request_cancels() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/report.pdf");
        let worker = DocWorker::spawn(path, None).unwrap();
        std::thread::scope(|scope| {
            let worker = &worker;
            let (started, ready) = mpsc::sync_channel(0);
            let first = scope.spawn(move || worker.estimate_size_with(CompressLevel::Balanced, 1, move |snapshot, cancelled| {
                started.send(()).unwrap();
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
                while !cancelled.load(Ordering::Relaxed) && std::time::Instant::now() < deadline {
                    std::thread::yield_now();
                }
                assert!(cancelled.load(Ordering::Relaxed));
                assert!(worker.estimate_job.try_lock().is_err());
                snapshot.run(cancelled)
            }));
            ready.recv().unwrap();
            let size = worker.estimate_size(CompressLevel::Light).unwrap();
            assert_eq!(first.join().unwrap(), Err(CoreError::Cancelled));
            assert!(size > 0);
        });
    }

    #[test]
    fn estimate_stale_cancel_does_not_stop_new_request() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/report.pdf");
        let worker = DocWorker::spawn(path, None).unwrap();
        let size = worker.estimate_size_with(CompressLevel::Light, 2, |snapshot, cancelled| {
            worker.cancel_estimate(1);
            snapshot.run(cancelled)
        }).unwrap();
        assert!(size.bytes > 0);
    }

    #[test]
    fn estimate_cancel_stops_active_snapshot() {
        check_active_estimate_cancel(false);
    }

    #[test]
    fn closing_worker_cancels_active_estimate() {
        check_active_estimate_cancel(true);
    }

    fn check_active_estimate_cancel(close: bool) {
        use std::time::Duration;

        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/report.pdf");
        let worker = DocWorker::spawn(path, None).unwrap();
        std::thread::scope(|scope| {
            let worker = &worker;
            let (started, ready) = mpsc::sync_channel(0);
            let (resume, wait) = mpsc::sync_channel(0);
            let (finished, result) = mpsc::sync_channel(1);
            scope.spawn(move || {
                let result = worker.estimate_size_with(CompressLevel::Balanced, 7, |snapshot, cancelled| {
                    started.send(()).unwrap();
                    wait.recv_timeout(Duration::from_secs(3)).unwrap();
                    assert!(cancelled.load(Ordering::Relaxed));
                    snapshot.run(cancelled)
                });
                finished.send(result).unwrap();
            });
            ready.recv_timeout(Duration::from_secs(3)).unwrap();
            if close {
                worker.close_estimates();
            } else {
                worker.cancel_estimate(7);
            }
            resume.send(()).unwrap();
            assert_eq!(result.recv_timeout(Duration::from_secs(3)).unwrap(), Err(CoreError::Cancelled));
            if close {
                assert_eq!(worker.estimate_size(CompressLevel::Light), Err(CoreError::Cancelled));
            } else {
                assert!(worker.estimate_size(CompressLevel::Light).unwrap() > 0);
            }
        });
    }

    #[test]
    fn file_status_queued_after_save_observes_the_saved_stamp() {
        let dir = std::env::temp_dir().join(format!("pdf-queued-status-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("document.pdf");
        std::fs::copy(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/report.pdf"), &path).unwrap();
        let w = DocWorker::spawn(path, None).unwrap();
        w.apply(w.pages().unwrap()[..1].to_vec()).unwrap();
        let (save_reply, save_rx) = mpsc::channel();
        let (status_reply, status_rx) = mpsc::channel();
        let tx = w.tx.as_ref().unwrap();
        tx.send(Request::Save { target: SaveTarget::Overwrite, limit: BACKUP_LIMIT_BYTES, clean_metadata: false, options: SaveOptions::default(), reply: save_reply }).unwrap();
        // Yanıt beklenmeden kuyruğa girer: aradaki geçici dosya/yer değiştirme adımı gözlenemez.
        tx.send(Request::FileStatus { reply: status_reply }).unwrap();
        assert_eq!(status_rx.recv().unwrap().unwrap(), FileStatus::Same);
        assert_eq!(save_rx.recv().unwrap().unwrap().info.page_count, 1);
        drop(w);
        std::fs::remove_dir_all(dir).unwrap();
    }

    // Önkontrolü atlayıp istekleri doğrudan kuyruğa koyar; yalnızca iş parçacığındaki kontrol iptal edebilir.
    #[test]
    fn worker_side_check_cancels_stale_requests() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/report.pdf");
        let w = DocWorker::spawn(path, None).unwrap();
        w.set_generation(2);
        let send = |generation| {
            let (reply, rx) = mpsc::channel();
            w.tx.as_ref().unwrap().send(Request::Render { index: 0, scale: 1.0, generation, screen: false, preview: false, reply }).unwrap();
            rx
        };
        let stale: Vec<_> = (0..5).map(|_| send(1)).collect();
        for rx in stale {
            assert!(matches!(rx.recv().unwrap(), Err(CoreError::Cancelled)));
        }
        assert!(send(2).recv().unwrap().is_ok());
    }

    // Erase kuyruğa Merge'den önce girer ama yanıtı beklenmez: Merge işçide, Erase'in sonucuyla denetlenir ve hiçbir şey yazmaz.
    #[test]
    fn merge_queued_after_erase_is_blocked_and_writes_nothing() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/redact_personal.pdf");
        let w = DocWorker::spawn(path, None).unwrap();
        let rect = crate::RectPt { x: 0., y: 0., w: 100., h: 100. };
        w.apply_draft(DraftOp::Add(vec![(0, rect, crate::Fill::White)])).unwrap();
        let target = std::env::temp_dir().join(format!("pdf-merge-race-{}.pdf", std::process::id()));
        let _ = std::fs::remove_file(&target);
        let (erase_reply, erase_rx) = mpsc::channel();
        let (merge_reply, merge_rx) = mpsc::channel();
        let tx = w.tx.as_ref().unwrap();
        tx.send(Request::Erase { limit: BACKUP_LIMIT_BYTES, confirmed: false, reply: erase_reply }).unwrap();
        tx.send(Request::Merge { order: vec![0], target: target.clone(), reply: merge_reply }).unwrap();
        assert!(erase_rx.recv().unwrap().is_ok());
        assert_eq!(merge_rx.recv().unwrap().unwrap_err(), CoreError::RedactPending);
        assert!(!target.exists());
    }

    // Silinen sayfa listeden çıkarılınca görünen sayaç sıfırlanır; Birleştir yine bütün kaynağı okuyacağından engellenir.
    #[test]
    fn merge_blocked_after_erased_page_is_removed() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/redact_personal.pdf");
        let w = DocWorker::spawn(path, None).unwrap();
        let rect = crate::RectPt { x: 0., y: 0., w: 100., h: 100. };
        w.apply_draft(DraftOp::Add(vec![(0, rect, crate::Fill::White)])).unwrap();
        w.erase().unwrap();
        w.apply(w.pages().unwrap()[1..].to_vec()).unwrap();
        assert_eq!(w.info().redacted, 0);
        assert!(w.has_unsaved_erasures().unwrap());
        let target = std::env::temp_dir().join(format!("pdf-merge-removed-{}.pdf", std::process::id()));
        assert_eq!(w.merge(vec![0], target.clone()).unwrap_err(), CoreError::RedactPending);
        assert!(!target.exists());
    }

    // Silinen sayfa listeden çıkarılıp kaydedilince Sil kaydı sona erer; Birleştir açılır.
    #[test]
    fn save_after_removing_erased_page_ends_the_pending_erasure() {
        let dir = std::env::temp_dir().join(format!("pdf-erase-removed-save-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("d.pdf");
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/redact_personal.pdf");
        let erased = "28491057310";
        let pdf = mupdf::pdf::PdfDocument::open(fixture.to_str().unwrap()).unwrap();
        let mut info = pdf.trailer().unwrap().get_dict("Info").unwrap().unwrap();
        info.dict_put("Title", pdf.new_string(erased).unwrap()).unwrap();
        let mut metadata = pdf.catalog().unwrap().get_dict("Metadata").unwrap().unwrap();
        let xml = format!("<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><description>{erased}</description></x:xmpmeta>");
        metadata.write_stream_buffer(&mupdf::Buffer::from_bytes(xml.as_bytes()).unwrap()).unwrap();
        pdf.save(path.to_str().unwrap()).unwrap();
        drop((info, metadata));
        drop(pdf);
        let w = DocWorker::spawn(path.clone(), None).unwrap();
        let drafts = w.search(erased, 0, 1, 100).unwrap().into_iter()
            .flat_map(|hit| hit.rects.into_iter().map(move |rect| (hit.page, rect, crate::Fill::White)))
            .collect::<Vec<_>>();
        assert!(!drafts.is_empty());
        w.apply_draft(DraftOp::Add(drafts)).unwrap();
        w.erase().unwrap();
        w.apply(w.pages().unwrap()[1..].to_vec()).unwrap();
        assert!(w.has_unsaved_erasures().unwrap());
        let saved = w.save(SaveTarget::Overwrite).unwrap();
        assert!(!saved.redaction_verified && !saved.history_cleared);
        assert_eq!(saved.info.redacted, 0);
        assert!(!w.has_unsaved_erasures().unwrap());
        let pdf = mupdf::pdf::PdfDocument::open(path.to_str().unwrap()).unwrap();
        assert_eq!(pdf.page_count().unwrap(), 1);
        assert!(pdf.trailer().unwrap().get_dict("Info").unwrap().is_none());
        assert!(pdf.catalog().unwrap().get_dict("Metadata").unwrap().is_none());
        assert!(pdf.load_page(0).unwrap().search(erased, 20).unwrap().is_empty());
        let bytes = std::fs::read(&path).unwrap();
        assert!(!bytes.windows(erased.len()).any(|b| b == erased.as_bytes()));
        drop(pdf);
        let target = dir.join("m.pdf");
        w.merge(vec![0], target.clone()).unwrap();
        assert!(target.exists());
        // Geri alma önceki gibi çalışır (geçmiş bu kayıtta silinmedi) ve hata vermez.
        let restored = w.undo().unwrap().unwrap();
        assert_eq!(restored.page_count, 2);
        assert!(restored.redacted > 0);
        drop(w);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
