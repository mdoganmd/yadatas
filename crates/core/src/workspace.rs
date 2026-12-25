//! Çalışma alanı: birden çok kaynak belge, ekrandaki sayfa listesi ve geri alma geçmişi. `Document` içerdiği için
//! yalnız `DocWorker` iş parçacığında yaşar.
use crate::document::{Document, SizePt};
use crate::page_info::{Layout, OnPage, PageInfo, PageUid};
use crate::page_info_write::PageInfoOutput;
use crate::edit::{identity, page_key, History, PageRef, State};
use crate::error::CoreError;
use crate::text::{rotate_rect, LinkTarget, PageLink, RectPt, SearchHit, TextLine};
use crate::worker::DocInfo;
use crate::save_options::{CompressLevel, EncryptionPolicy, EncryptionState, SaveOptions};
use crate::marks::{ApplyMarkResult, ImageId, Mark, MarkId, MarkOp, MarkOpView, MarkPage, MarkSnapshot, MarkStore, MarkView, MarksResult, Origin, PlacedMark};
use crate::fields::{self, FieldKey, FieldSnapshot, FieldStore, FieldValue, FieldsResult, FormInfo, SetFieldResult, Stored};
use crate::fields_read;
use crate::fields_write::{Shown, TempPage};
use crate::marks_read;
use std::collections::{HashMap, HashSet};
use crate::names::{localized_part_stem, unique_path};
use crate::produce::{io_err, placeholder, same_file, stamp_of, CompressionEstimate, Hooks, MergeEntry, OutlinePolicy, Stamp, WriteRequest, WriteWarning};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Üzerine yazmadan önce eski dosyanın belleğe alınabileceği en büyük boyut.
pub const BACKUP_LIMIT_BYTES: u64 = 200 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileStatus {
    Same,
    Changed,
    Missing,
}

pub(crate) fn status_of(now: Option<crate::produce::Stamp>, opened: Option<crate::produce::Stamp>) -> FileStatus {
    match now {
        None => FileStatus::Missing,
        Some(_) if now == opened => FileStatus::Same,
        Some(_) => FileStatus::Changed,
    }
}

pub enum SaveTarget {
    Overwrite,
    As(PathBuf),
}

#[derive(Debug)]
pub enum SaveOutcome {
    Reopened(SavedDocument),
    PlacedNotReopened(SavedDocument),
}

impl std::ops::Deref for SaveOutcome {
    type Target = SavedDocument;

    fn deref(&self) -> &Self::Target {
        match self {
            Self::Reopened(saved) | Self::PlacedNotReopened(saved) => saved,
        }
    }
}

#[derive(Debug)]
pub struct SavedDocument {
    pub info: DocInfo,
    pub history_cleared: bool,
    pub warnings: Vec<WriteWarning>,
    /// Kayıt silme doğrulamasından geçti (arayüz bildirimi için).
    pub redaction_verified: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum RecoveryOutcome {
    Written { encrypted: bool, warnings: Vec<WriteWarning> },
    MixedEncryption,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OriginStamp {
    pub size: u64,
    pub mtime_ns: Option<u64>,
}

#[derive(Debug, Default)]
pub struct SplitReport {
    pub written: Vec<PathBuf>,
    pub failed: Option<(usize, CoreError)>,
    pub warnings: Vec<WriteWarning>,
}

/// Şifre baytları bırakılırken üzerine sıfır yazılır; hiçbir yere yazdırılmaz.
#[derive(Clone)]
pub(crate) struct Secret(Vec<u8>);

impl From<String> for Secret {
    fn from(value: String) -> Self {
        Self(value.into_bytes())
    }
}

impl Secret {
    pub(crate) fn as_str(&self) -> &str {
        // Baytlar bir `String`'den geldi, geçerli UTF-8.
        std::str::from_utf8(&self.0).unwrap_or_default()
    }
}

impl Secret {
    pub(crate) fn dup(&self) -> Secret {
        Secret(self.0.clone())
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        for b in self.0.iter_mut() {
            // SAFETY: `b` geçerli, hizalı ve benzersiz bir `&mut u8`.
            unsafe { std::ptr::write_volatile(b, 0) };
        }
        std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    }
}

/// Süreç içinde tekil: kaynak kimliği (dizideki yer) yeniden kullanılır, içerik kimliği kullanılmaz.
fn next_uid() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

pub(crate) struct Source {
    /// İçerik değişince yenilenir; okunan metin buna bağlıdır.
    pub uid: u64,
    pub doc: Document,
    pub path: PathBuf,
    pub password: Option<Secret>,
    // MuPDF boş parolayı yeniden deneyince açık belgenin kimlik doğrulama durumunu değiştirir.
    pub needs_password: bool,
    pub encryption: Option<EncryptionState>,
    /// Açılıştaki dosya damgası (boyut + değişiklik zamanı); yazmadan önce karşılaştırılır.
    pub stamp: Option<crate::produce::Stamp>,
    /// Kaynak sayfa boyutları (kendi `/Rotate`'i uygulanmış, `PageRef.rotation` uygulanmamış).
    pub sizes: Vec<SizePt>,
    /// Üzerine yazılmış dosyanın bellekteki yedeği; doluysa dosya değil bu okunur ve diske asla yazılmaz.
    pub bytes: Option<Arc<Vec<u8>>>,
    /// Bu çalışma alanının belgesinin bir sürümü: birincil kaynak oldu (açılan dosya, Farklı kaydet sonrası yeni dosya) ya da onun
    /// bellekteki yedeği. Sonradan eklenen (ilgisiz) kaynaklarda `false`.
    pub lineage: bool,
    pub(crate) ocr_origin: Option<u32>,
    pub(crate) page_info_settings: Option<Arc<str>>,
}

pub struct SourceInfo {
    pub source: u32,
    pub pages: Vec<SizePt>,
    pub file_name: String,
}

pub(crate) struct Workspace {
    pub sources: Vec<Source>,
    pub list: Vec<PageRef>,
    pub(crate) page_uids: Vec<PageUid>,
    next_page_uid: u64,
    page_info: Arc<PageInfo>,
    page_info_preview: Option<PageInfo>,
    page_info_generation: Option<u64>,
    page_info_revision: u64,
    page_info_layout: Layout,
    preview_layout: Layout,
    pub history: History<State>,
    pub(crate) mark_snapshot: Arc<MarkSnapshot>,
    /// Bekleyen silme taslakları ve uygulanmış silmeler (geçmiş adımlarıyla birlikte geri alınır).
    pub(crate) drafts: Arc<crate::drafts::DraftSnapshot>,
    pub(crate) applied: Arc<Vec<crate::drafts::Applied>>,
    pub(crate) corrected_sources: Arc<HashSet<u32>>,
    pub(crate) next_draft: u64,
    /// Değişen form alanı değerleri (kaynak, tam ad). Dosya değerleri `field_store`'da.
    pub(crate) field_snapshot: Arc<FieldSnapshot>,
    /// Sayfa başına alan sürümü (`mark_rev` ile aynı sayaç); `key_of` içine `:f<sürüm>` olarak girer.
    field_rev: HashMap<MarkPage, u64>,
    pub(crate) field_store: FieldStore,
    /// Sayfa başına ekleme sürümü: sayfanın eklemeleri her değiştiğinde (ekle, güncelle, sil, geri al, yinele, kayıt) yeni bir değer alır ve `info().keys` içine `:m<sürüm>` olarak girer; sayfa önbellekleri böylece yalnız o sayfayı yeniden çizer. Değerler hiç yeniden kullanılmaz.
    mark_rev: HashMap<MarkPage, u64>,
    rev_counter: u64,
    pub(crate) mark_store: MarkStore,
    /// Yazı tipi yüzleri bu iş parçacığında bir kez yüklenir; ölçüm ve çizim paylaşır.
    pub(crate) fonts: std::cell::RefCell<crate::render::marks_draw::FontFaces>,
    edit_lines_cache: std::cell::RefCell<Option<(PageRef, crate::EditLines)>>,
    /// Arka planda okunan metin (`ocr/background.rs`); yalnız işçinin sayfa metni ve arama istekleri okur.
    pub(crate) read_text: crate::ocr::ReadText,
    pub(crate) backup_limit: u64,
    pub signed: bool,
    /// Geçerli dosyanın kaynağı: taban, şifre ve yer imleri ondan gelir (Kaydet sonrası yeni kaynağa geçer).
    pub primary: usize,
    pub(crate) encryption_policy: EncryptionPolicy,
    stale_save_at_primary: bool,
    /// İç damga bilinmese de belge kurtarılmış olabilir.
    pub(crate) recovered: Option<Option<Stamp>>,
}

struct EstimateSource {
    path: PathBuf,
    password: Option<Secret>,
    needs_password: bool,
    encryption: Option<EncryptionState>,
    stamp: Option<Stamp>,
    sizes: Vec<SizePt>,
    bytes: Option<Arc<Vec<u8>>>,
    lineage: bool,
    ocr_origin: Option<u32>,
    page_info_settings: Option<Arc<str>>,
}

impl EstimateSource {
    fn snapshot(source: &Source) -> Self {
        Self {
            path: source.path.clone(),
            password: source.password.clone(),
            needs_password: source.needs_password,
            encryption: source.encryption.clone(),
            stamp: source.stamp,
            sizes: source.sizes.clone(),
            bytes: source.bytes.clone(),
            lineage: source.lineage, ocr_origin: source.ocr_origin,
            page_info_settings: source.page_info_settings.clone(),
        }
    }

    fn open(self) -> Result<Source, CoreError> {
        let password = self.password.as_ref().map(Secret::as_str);
        let bytes = match self.bytes {
            Some(bytes) => bytes,
            None => {
                if stamp_of(&self.path) != self.stamp {
                    return Err(CoreError::SourceChanged);
                }
                // Tahmin kayıt sırasında açık dosyanın yer değiştirmesini engellememeli.
                let bytes = std::fs::read(&self.path).map_err(|err| io_err(&err))?;
                if stamp_of(&self.path) != self.stamp {
                    return Err(CoreError::SourceChanged);
                }
                Arc::new(bytes)
            }
        };
        let doc = Document::open_shared(bytes.clone(), password)?;
        Ok(Source { uid: next_uid(), doc, path: self.path, password: self.password, needs_password: self.needs_password,
            encryption: self.encryption, stamp: self.stamp, sizes: self.sizes, bytes: Some(bytes), lineage: self.lineage, ocr_origin: self.ocr_origin,
            page_info_settings: self.page_info_settings })
    }
}

pub(crate) struct EstimateSnapshot {
    sources: Vec<Option<EstimateSource>>,
    primary: usize,
    policy: EncryptionPolicy,
    req: WriteRequest,
    verify_redactions: bool,
    corrected: Arc<HashSet<u32>>,
    applied: Arc<Vec<crate::drafts::Applied>>,
    file_marks: HashMap<MarkPage, Vec<crate::marks::PlacedMark>>,
    images: crate::marks::ImageMap,
}

impl EstimateSnapshot {
    pub(crate) fn run(self, cancelled: &std::sync::atomic::AtomicBool) -> Result<CompressionEstimate, CoreError> {
        let mut sources = self.sources.into_iter().map(|source| {
            crate::produce::check_estimate(Some(cancelled))?;
            match source {
                Some(source) => source.open(),
                None => Ok(Source { uid: next_uid(), doc: placeholder(), path: PathBuf::new(), password: None, needs_password: false,
                    encryption: None, stamp: None, sizes: Vec::new(), bytes: Some(Arc::default()), lineage: false, ocr_origin: None,
                    page_info_settings: None }),
            }
        }).collect::<Result<Vec<_>, _>>()?;
        let primary = sources.remove(self.primary);
        let mut ws = Workspace::from_primary(primary, None);
        sources.insert(self.primary, ws.sources.pop().expect("birincil kaynak"));
        ws.sources = sources;
        ws.primary = self.primary;
        ws.encryption_policy = self.policy;
        ws.list.clone_from(&self.req.pages);
        ws.mark_snapshot = self.req.marks.clone().unwrap_or_default();
        ws.field_snapshot = self.req.fields.clone().unwrap_or_default();
        ws.corrected_sources = self.corrected;
        ws.applied = self.applied;
        ws.mark_store.file = self.file_marks;
        ws.mark_store.images = self.images;
        crate::produce::estimate(&ws, self.req, self.verify_redactions, cancelled)
    }
}

fn load_source(path: PathBuf, password: Option<String>) -> Result<Source, CoreError> {
    // Şifre en baştan `Secret` içinde: açma hatasında da bırakılırken sıfırlanır.
    open_source(path, password.map(|p| Secret(p.into_bytes())))
}

pub(crate) fn open_source(path: PathBuf, password: Option<Secret>) -> Result<Source, CoreError> {
    let stamp = stamp_of(&path);
    let (doc, needs_password) = Document::open_with_password_requirement(&path, password.as_ref().map(Secret::as_str))?;
    // shortcut: tüm sayfa boyutları açılışta okunur; on binlerce sayfalı belgede açılışı yavaşlatırsa tembel okumaya geç.
    let sizes = page_sizes(&doc)?;
    let encryption = source_encryption(&doc)?;
    Ok(Source { uid: next_uid(), doc, path, password, needs_password, encryption, stamp, sizes, bytes: None, lineage: false, ocr_origin: None,
        page_info_settings: None })
}

fn source_encryption(doc: &Document) -> Result<Option<EncryptionState>, CoreError> {
    let pdf = mupdf::pdf::PdfDocument::try_from(doc.inner.clone()).map_err(|_| CoreError::Corrupt)?;
    EncryptionState::read(&pdf).map_err(|_| CoreError::Corrupt)
}

fn page_sizes(doc: &Document) -> Result<Vec<SizePt>, CoreError> {
    (0..doc.page_count()).map(|i| doc.page_size(i)).collect()
}

/// Dosya içeriğinin bellekteki yedeğinden kaynak kurar (şifre aynı kalır; damga yok, diske hiç yazılmaz).
/// `lineage`: yedeklenen kaynağın kendi bayrağı (yedek asla yeni bayrak almaz).
pub(crate) fn backup_source(b: Arc<Vec<u8>>, path: PathBuf, password: Option<Secret>, sizes: Option<Vec<SizePt>>, lineage: bool, page_info_settings: Option<Arc<str>>) -> Result<Source, CoreError> {
    // shortcut: MuPDF copies the buffer, RAM ≈ 2× backup worst case; upgrade if the patched crate gets a no-copy buffer
    let (doc, needs_password) = Document::open_bytes_with_password_requirement(&b, password.as_ref().map(Secret::as_str))?;
    let sizes = match sizes {
        Some(sizes) => sizes,
        None => page_sizes(&doc)?,
    };
    let encryption = source_encryption(&doc)?;
    Ok(Source { uid: next_uid(), doc, path, password, needs_password, encryption, stamp: None, sizes, bytes: Some(b), lineage, ocr_origin: None,
        page_info_settings })
}

/// Form alanı olmayan belgede sayfa yüklenmez. Kaynak yeniden açılamazsa `false`.
pub(crate) fn has_signed_signature(src: &Source) -> bool {
    // `/AcroForm` alanı zaten açık belgeden okunur: alan yoksa imza da yoktur, ikinci açılış gerekmez.
    let Ok(open) = mupdf::pdf::PdfDocument::try_from(src.doc.inner.clone()) else { return false };
    if !open.has_acro_form().unwrap_or(false) {
        return false;
    }
    let Ok((doc, _)) = crate::produce::open_fresh(src) else { return false };
    if !doc.has_acro_form().unwrap_or(false) {
        return false;
    }
    let count = doc.page_count().unwrap_or(0);
    (0..count).any(|i| {
        let Ok(page) = doc.load_pdf_page(i) else { return false };
        let signed = page
            .widgets()
            .any(|w| matches!(w.r#type(), Ok(mupdf::WidgetType::Signature)) && w.is_signed().unwrap_or(false));
        signed
    })
}

pub(crate) fn rotated(size: SizePt, rotation: u16) -> SizePt {
    if rotation % 180 == 90 {
        SizePt { width: size.height, height: size.width }
    } else {
        size
    }
}

type Objects = [(mupdf::pdf::PdfAnnotationType, i32)];

/// Kayıttan sonra dosya kökenli eklemelerin nesne numaralarını yeniler; eşlenemeyen, sahipsiz bir
/// nesneye işaret etmesin diye `Origin::New` olur.
fn remap_origins(marks: &mut [PlacedMark], old: Option<&Objects>, new: Option<&Objects>) {
    let mapping: HashMap<i32, i32> = match (old, new) {
        (Some(old), Some(new)) if old.len() == new.len() && old.iter().zip(new).all(|(o, n)| o.0 == n.0) => {
            old.iter().zip(new).map(|(o, n)| (o.1, n.1)).collect()
        }
        _ => HashMap::new(),
    };
    for mark in marks {
        if let Origin::File { obj } = &mut mark.origin {
            match mapping.get(obj) {
                Some(&new_obj) => *obj = new_obj,
                None => mark.origin = Origin::New,
            }
        }
    }
}

/// Metin düzenini etkileyen bir şey (metin, yazı tipi, boyut, kalın/italik, dik çerçeve genişliği) değişti mi.
/// Yalnız taşınan ya da yüksekliği elle ayarlanan metin kutusu yeniden sığdırılmaz.
fn text_layout_changed(old: &Mark, new: &Mark) -> bool {
    match (old, new) {
        (
            Mark::TextBox { rect: r1, text: t1, font: f1, original: o1, size: s1, bold: b1, italic: i1, upright: u1, .. },
            Mark::TextBox { rect: r2, text: t2, font: f2, original: o2, size: s2, bold: b2, italic: i2, upright: u2, .. },
        ) => {
            let width = |r: &crate::RectPt, u: u16| if u % 180 == 90 { r.h } else { r.w };
            (t1, f1, o1, s1, b1, i1, u1) != (t2, f2, o2, s2, b2, i2, u2) || (width(r1, *u1) - width(r2, *u2)).abs() > 0.01
        }
        _ => true,
    }
}

type DraftMove = (MarkPage, u32, Arc<Vec<crate::drafts::Draft>>, bool);

struct PendingMarks {
    page: u32,
    marks: Arc<Vec<PlacedMark>>,
    objects: Option<Vec<(mupdf::pdf::PdfAnnotationType, i32)>>,
}

/// Hedef, açık kaynaklardan birinin dosyası mı.
fn self_sources_match(ws: &Workspace, target: &Path) -> bool {
    ws.sources.iter().any(|s| same_file(&s.path, target))
}

impl Workspace {
    pub fn open(path: PathBuf, password: Option<String>) -> Result<Workspace, CoreError> {
        let mut source = load_source(path, password)?;
        source.lineage = true;
        let mut workspace = Self::from_primary(source, None);
        workspace.load_file_page_info();
        Ok(workspace)
    }

    pub(crate) fn open_recovered(copy: PathBuf, original: PathBuf, password: Option<String>, expected: Option<OriginStamp>) -> Result<Workspace, CoreError> {
        let password = password.map(|p| Secret(p.into_bytes()));
        let bytes = Arc::new(std::fs::read(copy).map_err(|e| io_err(&e))?);
        let source = backup_source(bytes, original, password, None, true, None)?;
        let expected = expected.map(|stamp| {
            let modified = stamp.mtime_ns.and_then(|ns| std::time::UNIX_EPOCH.checked_add(std::time::Duration::from_nanos(ns)));
            (stamp.size, modified)
        });
        let mut workspace = Self::from_primary(source, Some(expected));
        workspace.load_file_page_info();
        Ok(workspace)
    }

    fn from_primary(source: Source, recovered: Option<Option<Stamp>>) -> Workspace {
        let signed = has_signed_signature(&source);
        let list = identity(0, source.doc.page_count());
        let encryption_policy = EncryptionPolicy::from_source(&source);
        let next_page_uid = list.len() as u64;
        let page_uids = (0..next_page_uid).map(PageUid).collect();
        Workspace {
            page_uids, next_page_uid, page_info: Arc::default(), page_info_preview: None,
            page_info_generation: None, page_info_revision: 0, page_info_layout: Layout::default(), preview_layout: Layout::default(),
            sources: vec![source], list, history: History::default(), signed, primary: 0, edit_lines_cache: Default::default(), read_text: Default::default(), corrected_sources: Arc::default(),
            field_snapshot: Arc::default(), field_rev: HashMap::new(), field_store: FieldStore::default(), mark_snapshot: Arc::default(), drafts: Arc::default(), applied: Arc::default(), next_draft: 0, mark_rev: HashMap::new(), rev_counter: 0, mark_store: MarkStore::default(), fonts: Default::default(), backup_limit: BACKUP_LIMIT_BYTES,
            recovered, encryption_policy, stale_save_at_primary: false,
        }
    }

    fn primary_stamp(&self) -> Option<Stamp> {
        self.recovered.unwrap_or(self.sources[self.primary].stamp)
    }

    pub(crate) fn original_write_stamp(&self, target: &Path) -> Result<Option<Stamp>, CoreError> {
        let source = &self.sources[self.primary];
        let expected = match self.recovered {
            Some(expected) => expected,
            None if source.bytes.is_some() && source.stamp.is_some() => source.stamp,
            _ => return Ok(None),
        };
        if target != source.path && !same_file(target, &source.path) {
            return Ok(None);
        }
        match expected {
            Some(stamp) if stamp_of(&source.path) == Some(stamp) => Ok(Some(stamp)),
            _ => Err(CoreError::SourceChanged),
        }
    }

    pub fn file_status(&self) -> FileStatus {
        status_of(stamp_of(self.path()), self.primary_stamp())
    }

    pub fn reload(&mut self) -> Result<DocInfo, CoreError> {
        let source = &self.sources[self.primary];
        // Önce aç: hata durumunda eski çalışma alanı ve geçmiş yerinde kalır.
        let password = if self.stale_save_at_primary { &self.encryption_policy.password } else { &source.password };
        let mut fresh = open_source(source.path.clone(), password.clone())?;
        fresh.lineage = source.lineage;
        self.signed = has_signed_signature(&fresh);
        self.list = identity(0, fresh.doc.page_count());
        self.page_uids = (0..self.list.len()).map(|_| self.new_page_uid()).collect();
        self.page_info = Arc::default();
        self.page_info_preview = None;
        self.refresh_page_info_layout();
        self.history = History::default();
        self.drafts = Arc::default();
        self.applied = Arc::default();
        self.corrected_sources = Arc::default();
        self.set_snapshot(Arc::default());
        self.set_field_snapshot(Arc::default());
        self.field_store = FieldStore::default();
        self.mark_store = MarkStore::default();
        self.encryption_policy = EncryptionPolicy::from_source(&fresh);
        self.stale_save_at_primary = false;
        self.sources = vec![fresh];
        self.edit_lines_cache.get_mut().take();
        self.read_text.clear();
        self.primary = 0;
        self.recovered = None;
        self.load_file_page_info();
        Ok(self.info())
    }

    pub fn add_source(&mut self, path: PathBuf, password: Option<String>) -> Result<SourceInfo, CoreError> {
        let file_name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        // Aynı dosya zaten açıksa ikinci bir tutamak açılmaz: açık tutamak üzerine yazmayı (Ctrl+S) kilitli gösterirdi.
        if let Some(i) = self.sources.iter().position(|s| s.bytes.is_none() && same_file(&s.path, &path)) {
            return Ok(SourceInfo { source: i as u32, pages: self.sources[i].sizes.clone(), file_name });
        }
        let source = load_source(path, password)?;
        let info = SourceInfo { source: self.sources.len() as u32, pages: source.sizes.clone(), file_name };
        self.sources.push(source);
        Ok(info)
    }

    /// Doğrular, geçici dosyaya yazar, doğrular, hedefin yerine koyar. `req.marks` verilmezse bekleyen eklemeler
    /// yazılmaz; hedef geçerli dosyaysa yeni sayfa kimliklerine taşınır.
    pub fn write(&mut self, req: crate::produce::WriteRequest) -> Result<crate::produce::WriteReport, CoreError> {
        let replaces_primary = self.sources[self.primary].bytes.is_none() && same_file(&req.target, self.path());
        // Anlık görüntü verilmişse bekleyen eklemeler zaten yazılıyor; eşlemeye gerek yok.
        let pending = (replaces_primary && req.marks.is_none()).then(|| self.pending_marks(&req.pages));
        let marks_written = req.marks.is_some();
        // Sabitleyerek yazım hiçbir açık kaynağın üzerine yazmaz (özgün dosya korunur).
        if req.flatten && self_sources_match(self, &req.target) {
            return Err(CoreError::FlattenSameFile);
        }
        // Geçerli dosyanın üzerine yazım, bekleyen alan değerlerinin hepsini yazmalı: yazılmayanlar eski nesne numaralarına bağlı kalırdı.
        if replaces_primary {
            let all = match &req.fields {
                Some(f) => Arc::ptr_eq(f, &self.field_snapshot),
                None => self.field_snapshot.is_empty(),
            };
            if !all {
                return Err(CoreError::InvalidField);
            }
        }
        let fields_written = req.fields.is_some();
        let result = crate::produce::write(self, req, &Hooks::default())?;
        if replaces_primary {
            self.edit_lines_cache.get_mut().take();
            self.forget_file_marks(self.primary as u32);
            // Bekleyen alan değerleri dosyaya yazıldı (anahtar aynı kaynağa bağlı kalır): boşalır.
            if fields_written {
                self.set_field_snapshot(Arc::default());
            }
            self.forget_file_fields(self.primary as u32);
            if let Some(pending) = pending {
                self.remap_pending_marks(pending);
            } else if marks_written {
                // Bekleyen eklemeler dosyaya yazıldı; sonraki kayıt onları ikinci kez yazmasın.
                self.set_snapshot(Arc::default());
            }
            self.release_unreferenced();
        }
        Ok(result)
    }

    /// Geçerli dosyanın yolu.
    pub fn path(&self) -> &Path {
        &self.sources[self.primary].path
    }

    pub fn origin_stamp(&self) -> Option<OriginStamp> {
        let (size, modified) = self.primary_stamp()?;
        let mtime_ns = modified.and_then(|time| {
            let duration = time.duration_since(std::time::UNIX_EPOCH).ok()?;
            u64::try_from(duration.as_nanos()).ok()
        });
        Some(OriginStamp { size, mtime_ns })
    }

    /// Bellekteki yedeklerin toplam bayt sayısı (bırakılmış kaynaklar boş sayılır).
    pub fn backup_bytes(&self) -> u64 {
        self.sources.iter().filter_map(|s| s.bytes.as_ref()).map(|b| b.len() as u64).sum()
    }

    /// Ne geçerli listede ne geri alma/yineleme adımlarında geçen bellek kaynağını bırakır; sıra numaraları kaymasın diye
    /// yuva boş bir yer tutucu olarak kalır (`bytes` boş: bırakılmış).
    pub fn release_unreferenced(&mut self) {
        if !self.read_text.is_empty() {
            // Okunan metin yalnız listede ya da geri alma/yinelemede duran kaynaklar için tutulur.
            let used: HashSet<u64> = self.list.iter().chain(self.history.pages()).map(|r| self.sources[r.source as usize].uid).collect();
            self.read_text.retain(|key, _| used.contains(&key.0));
        }
        if !self.mark_store.images.is_empty() {
            let before = Arc::clone(&self.mark_snapshot);
            let used = self.referenced_images();
            let (loaded, file) = (&self.mark_store.loaded, &self.mark_store.file);
            let images = &mut self.mark_store.images;
            let count = images.len();
            images.retain(|id, _| self.mark_store.unplaced.contains(id) || used.contains(id));
            if images.len() != count {
                // Geçmişten çıkmış bir sayfanın görsel başvuruları, sayfa yeniden eklenirse geri gelmez.
                let mut pruned = HashMap::new();
                for snapshot in std::iter::once(&mut self.mark_snapshot)
                    .chain(self.history.steps_mut().map(|step| &mut step.marks))
                {
                    let replacement = pruned.entry(Arc::as_ptr(snapshot)).or_insert_with(|| {
                        let mut snapshot = Arc::clone(snapshot);
                        let missing = |placed: &PlacedMark| {
                            placed.mark.image().is_some_and(|id| !images.contains_key(&id))
                        };
                        if snapshot.values().any(|marks| marks.iter().any(missing)) {
                            Arc::make_mut(&mut snapshot).retain(|key, marks| {
                                if !marks.iter().any(missing) {
                                    return true;
                                }
                                Arc::make_mut(marks).retain(|placed| !missing(placed));
                                // Boş girdi, silinmiş dosya açıklamalarının geri gelmesini önler.
                                !marks.is_empty() || !loaded.contains(key) || file.get(key).is_some_and(|f| !f.is_empty())
                            });
                        }
                        snapshot
                    });
                    *snapshot = Arc::clone(replacement);
                }
            }
            // Budanan görselli eklemeler sayfanın görünümünü değiştirir: sürüm yükselsin.
            if !Arc::ptr_eq(&before, &self.mark_snapshot) {
                let pruned = std::mem::replace(&mut self.mark_snapshot, before);
                self.set_snapshot(pruned);
            }
        }
        if self.backup_bytes() == 0 {
            return;
        }
        let mut used: std::collections::HashSet<u32> = self.list.iter().chain(self.history.pages()).map(|r| r.source).collect();
        used.insert(self.primary as u32);
        for (i, s) in self.sources.iter_mut().enumerate() {
            if s.bytes.as_ref().is_some_and(|b| !b.is_empty()) && !used.contains(&(i as u32)) {
                s.doc = placeholder();
                s.bytes = Some(Arc::new(Vec::new()));
                s.sizes.clear();
            }
        }
    }

    pub(crate) fn save_request(&self, target: PathBuf, clean_metadata: bool, options: SaveOptions) -> WriteRequest {
        WriteRequest {
            merge: false,
            pages: self.list.clone(), target, keep_encryption: true, outline: OutlinePolicy::Remap,
            allow_replace: true, marks: self.pending_snapshot(), fields: self.pending_fields(),
            flatten: false, redactions: None, clean_metadata, options,
            page_info: self.page_info_output((0..self.list.len()).map(Some), false),
        }
    }

    pub(crate) fn estimate_snapshot(&self, level: CompressLevel) -> EstimateSnapshot {
        let mut req = self.save_request(self.path().to_path_buf(), false, SaveOptions { compress: Some(level), security: None });
        let verify_redactions = !self.applied.is_empty();
        let (_, excluded) = self.save_redactions();
        if let Some(excluded) = excluded {
            let base = self.base_source(&req.pages);
            let used: HashSet<_> = req.pages.iter().map(|p| p.source).collect();
            req.clean_metadata = excluded.iter().any(|a| used.contains(&a.page.0) || self.same_metadata_source(base, a.page.0));
        }
        req.redactions = self.pending_redactions(&req.pages);
        let mut used: HashSet<_> = req.pages.iter().map(|p| p.source as usize).collect();
        used.insert(self.primary);
        let sources = self.sources.iter().enumerate().map(|(i, s)| used.contains(&i).then(|| EstimateSource::snapshot(s))).collect();
        let file_marks = req.marks.iter().flat_map(|snapshot| snapshot.keys()).filter_map(|key| {
            self.mark_store.file.get(key).map(|marks| (*key, marks.clone()))
        }).collect();
        EstimateSnapshot { sources, primary: self.primary, policy: self.encryption_policy.clone(), req, verify_redactions,
            corrected: self.corrected_sources.clone(), applied: self.applied.clone(), file_marks, images: self.mark_store.images.clone() }
    }

    pub fn write_recovery(&mut self, target: &Path) -> Result<RecoveryOutcome, CoreError> {
        self.write_recovery_with(target, &Hooks::default())
    }

    pub(crate) fn write_recovery_with(&mut self, target: &Path, hooks: &Hooks) -> Result<RecoveryOutcome, CoreError> {
        let mut seen = HashSet::new();
        for page in &self.list {
            if !seen.insert(page.source) {
                continue;
            }
            let source = &self.sources[page.source as usize];
            // İlk kaynak ve kaydedilmiş sürümleri oturum politikasını izler; dış kaynaklar izinsiz açılmaz.
            if page.source != 0 && source.needs_password && !source.lineage {
                return Ok(RecoveryOutcome::MixedEncryption);
            }
        }

        // Kurtarma hedefi açık bir kaynaksa yazıcı onu yerinde değiştirebilir.
        if self_sources_match(self, target) {
            return Err(CoreError::TargetExists);
        }
        let mut req = self.save_request(target.to_owned(), false, SaveOptions::default());
        if let Some(snapshot) = &mut req.marks {
            for marks in Arc::make_mut(snapshot).values_mut() {
                if marks.iter().any(|mark| crate::marks_write::is_bake_box(&mark.mark)) {
                    for placed in Arc::make_mut(marks) {
                        if let Mark::TextBox { bake, .. } = &mut placed.mark {
                            *bake = false;
                        }
                    }
                }
            }
        }
        let (_, excluded) = self.save_redactions();
        let off_page = excluded.as_deref().map(Vec::as_slice).unwrap_or_default();
        let placed = crate::produce::write_releasing(self, req, hooks, None, off_page, None)?;
        Ok(RecoveryOutcome::Written { encrypted: placed.policy.password_required, warnings: placed.report.warnings })
    }

    fn save_redactions(&self) -> (bool, Option<Arc<Vec<crate::drafts::Applied>>>) {
        let keys: HashSet<_> = self.list.iter().map(|p| (p.source, p.page)).collect();
        let verified = self.applied.iter().any(|a| keys.contains(&a.page));
        (verified, self.redactions_where(|a| !keys.contains(&a.page)))
    }

    pub fn save(&mut self, target: SaveTarget, limit: u64, hooks: &Hooks, clean_metadata: bool, options: SaveOptions) -> Result<SaveOutcome, CoreError> {
        options.validate()?;
        let p = self.primary;
        let cur = self.sources[p].path.clone();
        let create_original = self.recovered.is_some()
            && matches!(&target, SaveTarget::As(t) if *t == cur)
            && matches!(std::fs::symlink_metadata(&cur), Err(e) if e.kind() == std::io::ErrorKind::NotFound);
        let (mut path, overwrite_requested) = match target {
            SaveTarget::Overwrite => (cur.clone(), true),
            SaveTarget::As(t) => (t, false),
        };
        let target_stamp = if !create_original {
            self.original_write_stamp(&path)?
        } else {
            None
        };
        if target_stamp.is_some() {
            path = cur.clone();
        }
        // Bellek kaynağı dosyayı tutmadığı için kayıt yeni bir kaynak açar.
        let overwrite = self.sources[p].bytes.is_none() && (overwrite_requested || same_file(&path, &cur));
        self.edit_lines_cache.get_mut().take();
        let total_limit = limit;
        let limit = total_limit.saturating_sub(self.image_bytes(&self.referenced_images()));
        // Yedek yalnızca bellekte; toplam yedek sınırı aşılırsa geçmiş silinir.
        self.release_unreferenced();
        let mut dropped = None;
        let mut swap_in: Option<(usize, Source)> = None;
        if !overwrite {
            let old = self.sources.iter().enumerate().position(|(i, s)| {
                i != p && s.bytes.is_none() && same_file(&s.path, &path)
                    && !self.list.iter().any(|r| r.source == i as u32)
                    && self.history.pages().any(|r| r.source == i as u32)
            });
            if let Some(i) = old {
                // Belleğe taşımadan önce denetle: taşıma kaynak damgasını kaldırır.
                if self.sources.iter().any(|s| s.bytes.is_none() && crate::produce::stamp_of(&s.path) != s.stamp) {
                    return Err(CoreError::SourceChanged);
                }
                let src = &self.sources[i];
                let len = std::fs::metadata(&src.path).map_err(|e| io_err(&e))?.len();
                if len.saturating_add(self.backup_bytes()) <= limit {
                    let bytes = Arc::new(std::fs::read(&src.path).map_err(|e| io_err(&e))?);
                    // Bellek kopyası yerelde tutulur; kaynak ancak çıktı doğrulandıktan sonra (yer değiştirmeden hemen önce) ona geçer.
                    swap_in = Some((i, backup_source(bytes, src.path.clone(), src.password.as_ref().map(Secret::dup), Some(src.sizes.clone()), src.lineage, src.page_info_settings.clone())
                        .map_err(|_| CoreError::Corrupt)?));
                } else {
                    // Bırakma yazıcıda, geçici çıktı doğrulandıktan sonra yapılır.
                    dropped = Some(i);
                }
            }
        }
        let backup = if overwrite {
            let len = std::fs::metadata(&cur).map_err(|e| io_err(&e))?.len();
            if len.saturating_add(self.backup_bytes()) <= limit {
                Some(Arc::new(std::fs::read(&cur).map_err(|e| io_err(&e))?))
            } else {
                None
            }
        } else {
            None
        };
        let old_lineage = self.sources[p].lineage;
        let old_uid = self.sources[p].uid;
        let old_sizes = self.sources[p].sizes.clone();
        let old_pw = self.sources[p].password.as_ref().map(|s| s.dup());
        let old_page_info = self.sources[p].page_info_settings.clone();
        let hist = std::mem::take(&mut self.history);
        // Yedeğe yer yoksa `write` listeyi kendisi özdeşliğe çevirir: taslakların yeni sayfalara taşınması için eşleme önceden kurulur.
        let moves = self.draft_moves();
        let (verified, excluded) = self.save_redactions();
        let mut req = self.save_request(path.clone(), clean_metadata, options);
        // Dosya bu sırada yeniden oluşursa Farklı kaydet onu ezmemeli.
        req.allow_replace = !create_original;
        let off_page = excluded.as_deref().map(Vec::as_slice).unwrap_or_default();
        let release = swap_in.map(|(i, s)| (i, Some(s))).or(dropped.map(|i| (i, None)));
        let placed = match crate::produce::write_releasing(self, req, hooks, release, off_page, target_stamp) {
            Ok(placed) => placed,
            Err(e) => {
                self.history = hist;
                // Yalnız yazıcı kaynağı bıraktıysa (doğrulama geçti, sonra yer değiştirme başarısız) yeniden açılır.
                if let Some(i) = dropped.filter(|i| self.sources[*i].bytes.as_ref().is_some_and(|b| b.is_empty())) {
                    let src = &self.sources[i];
                    let lineage = src.lineage;
                    let page_info_settings = src.page_info_settings.clone();
                    match open_source(src.path.clone(), src.password.as_ref().map(Secret::dup)) {
                        Ok(mut src) => {
                            src.lineage = lineage;
                            src.page_info_settings = page_info_settings;
                            self.sources[i] = src;
                        }
                        Err(_) => {
                            self.history.clear();
                            self.sources[i].sizes.clear();
                            return Err(e);
                        }
                    }
                }
                return Err(e);
            }
        };
        let same_path = overwrite || path == cur || same_file(&path, &cur);
        let warnings = placed.report.warnings;
        let mut history_cleared = dropped.is_some();
        let mut hist = hist;
        if let Some(i) = dropped {
            hist.clear();
            self.sources[i].sizes.clear();
        }
        let fresh = if overwrite {
            self.encryption_policy = placed.policy;
            self.stale_save_at_primary = false;
            // `write` kaynağı yeniden açtı (liste özdeşlik, geçmiş boş); eski içerik bellekten ayrı bir kaynak olur.
            // Yedek aynı içeriktir: kimliği korunur, geri alınca yeniden okunmaz.
            let old = backup.and_then(|b| backup_source(b, cur, old_pw, Some(old_sizes), old_lineage, old_page_info).ok())
                .map(|old| Source { uid: old_uid, ..old });
            if placed.reopened == Some(false) {
                if let Some(old) = old {
                    self.sources[p] = old;
                }
                self.stale_save_at_primary = true;
                if self.sources[p].bytes.is_none() {
                    self.sources[p].bytes = Some(Arc::default());
                }
                self.sources[p].stamp = placed.stamp;
                self.history = hist;
                return Ok(SaveOutcome::PlacedNotReopened(SavedDocument { info: self.info(), history_cleared, warnings, redaction_verified: verified }));
            }
            match old {
                Some(old) => Some(std::mem::replace(&mut self.sources[p], old)),
                None => {
                    history_cleared = true;
                    self.forget_file_marks(p as u32);
                    self.set_field_snapshot(Arc::default());
                    self.forget_file_fields(p as u32);
                    None
                }
            }
        } else {
            let reopen = || open_source(path, placed.policy.password.clone());
            #[cfg(test)]
            let reopen = || if hooks.fail_reopen { Err(CoreError::SavedReopenFailed) } else { reopen() };
            match reopen() {
                Ok(mut s) => {
                    self.encryption_policy = placed.policy;
                    self.stale_save_at_primary = false;
                    s.lineage = true;
                    self.carry_read_text(&self.list.clone(), s.uid);
                    Some(s)
                }
                Err(_) => {
                    if same_path {
                        self.encryption_policy = placed.policy;
                        self.stale_save_at_primary = true;
                        self.recovered = None;
                        self.sources[p].stamp = placed.stamp;
                    }
                    self.history = hist;
                    return Ok(SaveOutcome::PlacedNotReopened(SavedDocument { info: self.info(), history_cleared, warnings, redaction_verified: verified }));
                }
            }
        };
        let reused = fresh.is_none();
        if let Some(src) = fresh {
            self.signed = has_signed_signature(&src);
            self.replace_written_pages(&self.list.clone(), self.sources.len() as u32, src.doc.page_count());
            self.primary = self.sources.len();
            self.sources.push(src);
            self.history = hist;
            self.history.clear_future();
        }
        self.apply_draft_moves(moves, reused);
        // Yazılan dosya artık kaynak: bekleyen Sil kaydı kalmaz. Geçmişteki eski kayıtlar geri almayla döner.
        self.applied = Arc::default();
        self.corrected_sources = Arc::default();
        if verified {
            // Silmeli kayıttan sonra silme öncesine dönülmez; silinmemiş içeriği tutan bellek kaynakları ve yedek bırakılır.
            self.history.clear();
            history_cleared = true;
        }
        // Eklemeler dosyaya yazıldı: kaydedilen dosya artık kaynak, bekleyen ekleme kalmadı.
        self.set_snapshot(Arc::default());
        // Alan değerleri de dosyaya yazıldı (anahtarları eski kaynağa bağlıydı; geçmiş adımları onu tutar).
        self.set_field_snapshot(Arc::default());
        self.load_file_page_info();
        self.release_unreferenced();
        if self.page_info.image().is_some() {
            while self.backup_bytes().saturating_add(self.image_bytes(&self.referenced_images())) > total_limit
                && self.history.drop_oldest()
            {
                history_cleared = true;
                self.release_unreferenced();
            }
        }
        self.recovered = None;
        Ok(SaveOutcome::Reopened(SavedDocument { info: self.info(), history_cleared, warnings, redaction_verified: verified }))
    }

    /// Formu sabitleyerek (alanlar sayfaya basılı, `/AcroForm` yok) yeni bir dosyaya yazar. Açık dosyanın üzerine yazılmaz;
    /// çalışma alanı, geçmiş ve kaynaklar değişmez, sekme kirli kalır.
    pub fn save_flattened(&mut self, target: PathBuf, clean_metadata: bool) -> Result<Vec<WriteWarning>, CoreError> {
        if self_sources_match(self, &target) {
            return Err(CoreError::FlattenSameFile);
        }
        let req = WriteRequest {
            merge: false,
            options: Default::default(),
            pages: self.list.clone(),
            target,
            keep_encryption: true,
            outline: OutlinePolicy::Remap,
            allow_replace: true,
            marks: self.pending_snapshot(),
            fields: self.pending_fields(),
            flatten: true,
            redactions: self.pending_redactions(&self.list),
            clean_metadata,
            page_info: self.page_info_output((0..self.list.len()).map(Some), false),
        };
        Ok(crate::produce::write(self, req, &Hooks::default())?.warnings)
    }

    #[cfg(test)]
    pub fn extract(&mut self, pages: Vec<PageRef>, dir: &Path, base: &str) -> Result<(PathBuf, Vec<WriteWarning>), CoreError> {
        self.extract_with_uids(pages, &[], dir, base, false)
    }

    pub fn extract_with_uids(&mut self, pages: Vec<PageRef>, uids: &[Option<PageUid>], dir: &Path, base: &str, english_names: bool) -> Result<(PathBuf, Vec<WriteWarning>), CoreError> {
        let indexes: Vec<_> = pages.iter().enumerate().map(|(i, page)| {
            if let Some(uid) = uids.get(i).copied().flatten() {
                return self.page_uids.iter().position(|&candidate| candidate == uid)
                    .filter(|&at| (page.source, page.page) == (self.list[at].source, self.list[at].page));
            }
            self.list.iter().position(|candidate| candidate == page)
        }).collect();
        let nums: Vec<u32> = pages.iter().zip(&indexes).map(|(r, index)| index.map_or(r.page, |i| i as u32) + 1).collect();
        let target = unique_path(dir, &localized_part_stem(base, &nums, english_names));
        let redactions = self.source_redactions(&pages);
        // Yeni bir dosya yazılır: silinen metin belge bilgisinde de olabilir, silmeli yazımda bilgi ve XMP hep temizlenir.
        let req = WriteRequest { merge: false, options: Default::default(), clean_metadata: redactions.is_some(), redactions, pages, target: target.clone(), keep_encryption: false, outline: OutlinePolicy::Remap, allow_replace: false, marks: self.pending_snapshot(), fields: self.pending_fields(), flatten: false,
            page_info: self.page_info_output(indexes.into_iter(), true) };
        let rep = crate::produce::write(self, req, &Hooks::default())?;
        Ok((target, rep.warnings))
    }

    #[cfg(test)]
    pub fn split(&mut self, parts: Vec<Vec<u32>>, dir: &Path, base: &str, fail_part: Option<usize>) -> SplitReport {
        self.split_named(parts, dir, base, fail_part, false)
    }

    /// `parts`: geçerli dosyanın 0 tabanlı sayfa numaraları. İlk hatada durur; yazılanlar kalır.
    pub fn split_named(&mut self, parts: Vec<Vec<u32>>, dir: &Path, base: &str, fail_part: Option<usize>, english_names: bool) -> SplitReport {
        let mut rep = SplitReport::default();
        for (i, part) in parts.into_iter().enumerate() {
            let nums: Vec<u32> = part.iter().map(|p| p + 1).collect();
            let target = unique_path(dir, &localized_part_stem(base, &nums, english_names));
            let pages = part.iter().map(|&page| self.page_ref(page)).collect::<Result<Vec<_>, _>>();
            let pages = match pages {
                Ok(pages) => pages,
                Err(_) => {
                    rep.failed = Some((i, CoreError::InvalidPages));
                    break;
                }
            };
            let redactions = self.source_redactions(&pages);
            // Yeni bir dosya yazılır: silinen metin belge bilgisinde de olabilir, silmeli yazımda bilgi ve XMP hep temizlenir.
            let req = WriteRequest { merge: false, options: Default::default(), clean_metadata: redactions.is_some(), redactions, pages, target: target.clone(), keep_encryption: false, outline: OutlinePolicy::Remap, allow_replace: false, marks: self.pending_snapshot(), fields: self.pending_fields(), flatten: false,
                page_info: self.page_info_output(part.iter().map(|&index| Some(index as usize)), true) };
            #[allow(clippy::needless_update)] // test kancaları yalnız test derlemesinde var
            let hooks = Hooks { fail_rename: fail_part == Some(i), ..Default::default() };
            match crate::produce::write(self, req, &hooks) {
                Ok(r) => {
                    for w in r.warnings {
                        if !rep.warnings.contains(&w) {
                            rep.warnings.push(w);
                        }
                    }
                    rep.written.push(target);
                }
                Err(e) => {
                    rep.failed = Some((i, e));
                    break;
                }
            }
        }
        rep
    }

    /// Son kayıttan ya da yüklemeden beri bir Sil kaydı var mı; sayfa listeden çıkarılsa da sürer (Birleştir bütün kaynağı okur).
    pub fn has_unsaved_erasures(&self) -> bool {
        !self.applied.is_empty() || !self.corrected_sources.is_empty()
    }

    pub(crate) fn pending_merge_error(&self) -> Option<CoreError> {
        if !self.has_unsaved_erasures() {
            None
        } else if self.applied.is_empty() {
            Some(CoreError::EditPending)
        } else {
            Some(CoreError::RedactPending)
        }
    }

    pub fn source_paths(&self) -> Vec<PathBuf> {
        self.sources.iter().map(|s| s.path.clone()).collect()
    }

    /// Silinmiş ama kaydedilmemiş yer varsa birleştirme başlamaz (dosyadaki silinmemiş hâl yazılırdı); denetim işçi kuyruğunda, yazmadan önce.
    pub fn merge(&mut self, order: Vec<u32>, target: PathBuf) -> Result<Vec<WriteWarning>, CoreError> {
        if let Some(error) = self.pending_merge_error() {
            return Err(error);
        }
        let mut pages = Vec::new();
        let mut entries = Vec::new();
        for &s in &order {
            let s = self.ocr_source_in(s, &self.list).unwrap_or(s);
            let src = self.sources.get(s as usize).ok_or(CoreError::InvalidPages)?;
            let name = src.path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            entries.push(MergeEntry { name, source: s, start: pages.len() as u32 });
            pages.extend(identity(s, src.doc.page_count()));
        }
        let req = WriteRequest { merge: true, options: Default::default(), pages, target, keep_encryption: false, outline: OutlinePolicy::PerEntry(entries), allow_replace: false, marks: None, fields: None, flatten: false, redactions: None, clean_metadata: false, page_info: None };
        Ok(crate::produce::write(self, req, &Hooks::default())?.warnings)
    }

    pub fn list(&self) -> &[PageRef] {
        &self.list
    }

    fn display_size(&self, r: &PageRef) -> SizePt {
        rotated(self.sources[r.source as usize].sizes[r.page as usize], r.rotation)
    }

    fn key_of(&self, later_copy: bool, r: &PageRef) -> String {
        let key = (r.source, r.page);
        let mut out = page_key(r);
        // Kayıtta düşecek (salt okunur) alanlı kopya, aynı sayfanın doldurulabilir kopyasıyla önbellek anahtarını paylaşmaz.
        if later_copy {
            out.push_str(":x");
        }
        if let Some(rev) = self.mark_rev.get(&key) {
            out = format!("{out}:m{rev}");
        }
        if let Some(rev) = self.field_rev.get(&key) {
            out = format!("{out}:f{rev}");
        }
        out
    }

    /// Alan dizini (kaynak başına bir kez kurulur; sayfa yüklenmez). Kurulamazsa boş dizin: yalnız sayfa anahtarları dar kalır.
    fn ensure_index(&mut self, source: u32) {
        if !self.field_store.index.contains_key(&source) {
            let index = self.sources.get(source as usize).and_then(|s| fields_read::build_index(&s.doc).ok()).unwrap_or_default();
            self.field_store.index.insert(source, index);
        }
    }

    /// Alan değerleri değişince, değişen adın geçtiği her sayfaya (başka sayfalar dahil) yeni sürüm verir.
    pub(crate) fn set_field_snapshot(&mut self, new: Arc<FieldSnapshot>) {
        let old = Arc::clone(&self.field_snapshot);
        let mut changed: Vec<&FieldKey> = old.keys().chain(new.keys()).filter(|k| old.get(*k) != new.get(*k)).collect();
        changed.sort();
        changed.dedup();
        for key in changed {
            self.ensure_index(key.0);
            let mut pages = self.field_store.index[&key.0].pages_by_name.get(&(key.1.clone(), key.2)).cloned().unwrap_or_default();
            // Dizin kurulamadıysa yüklü sayfalardan: sayfa anahtarı yine değişir (görüntüleyici ve küçük resim önbellekleri).
            for (&(source, page), views) in &self.field_store.file {
                if source == key.0 && !pages.contains(&page) && views.iter().any(|v| v.name == key.1 && fields::class(&v.kind) == key.2) {
                    pages.push(page);
                }
            }
            // Dizin bu adı bilmiyorsa (kurulamadı) kaynağın bütün sayfaları etkilenmiş sayılır.
            if !self.field_store.index[&key.0].pages_by_name.contains_key(&(key.1.clone(), key.2)) {
                pages = (0..self.sources[key.0 as usize].sizes.len() as u32).collect();
            }
            for page in pages {
                self.rev_counter += 1;
                self.field_rev.insert((key.0, page), self.rev_counter);
            }
        }
        self.field_snapshot = new;
        // Son değişen alan özgün değerine dönmüşse geçici belgeler hemen bırakılır.
        self.prune_temp();
    }

    /// Değeri değişmiş alanların geçtiği sayfalar; dizini olmayan kaynakların bütün sayfaları temkinli olarak sayılır.
    fn field_pages(&self) -> (HashSet<MarkPage>, HashSet<u32>) {
        let (mut pages, mut unindexed) = (HashSet::new(), HashSet::new());
        for (source, name, class) in self.field_snapshot.keys() {
            match self.field_store.index.get(source) {
                None => {
                    unindexed.insert(*source);
                }
                Some(index) => match index.pages_by_name.get(&(name.clone(), *class)) {
                    Some(list) => pages.extend(list.iter().map(|&p| (*source, p))),
                    // Dizin bu adı bilmiyor (kurulamadı): kaynağın her sayfası etkilenmiş olabilir.
                    None => {
                        unindexed.insert(*source);
                    }
                },
            }
        }
        (pages, unindexed)
    }

    #[cfg(test)]
    pub(crate) fn field_snapshot_is_empty(&self) -> bool {
        self.field_snapshot.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn field_value_ptr(&self, name: &str) -> Arc<Stored> {
        Arc::clone(&self.field_snapshot[&(self.primary as u32, name.to_string(), 0)])
    }

    #[cfg(test)]
    pub(crate) fn image_count(&self) -> usize {
        self.mark_store.images.len()
    }

    pub fn form_info(&self) -> FormInfo {
        fields_read::form_info(&self.sources[self.primary].doc)
    }

    fn load_fields(&mut self, key: MarkPage) -> Result<(), CoreError> {
        if self.field_store.loaded.contains(&key) {
            return Ok(());
        }
        let read = fields_read::read_page(&self.sources[key.0 as usize].doc, key.1)?;
        self.field_store.file.insert(key, read.fields);
        self.field_store.loaded.insert(key);
        if read.skipped {
            self.field_store.skipped.insert(key);
        }
        Ok(())
    }

    /// Özgün grup değeri (yalnız onay kutusu ve seçenek düğmesinde; dizinden). Türü uymayan aynı adlı alanın değeri alınmaz.
    fn original_of(&self, source: u32, view: &fields::FieldView) -> Option<&Stored> {
        if !matches!(view.kind, fields::FieldKind::Checkbox { .. } | fields::FieldKind::Radio { .. }) {
            return None;
        }
        self.field_store.index.get(&source)?.original.get(&(view.name.clone(), fields::class(&view.kind))).filter(|s| fields::kind_matches(&view.kind, &s.value))
    }

    /// Kutunun geçerli değeri: anlık görüntü, yoksa özgün grup değeri, yoksa dosyadaki değer (türü uyanlar).
    fn field_value(&self, source: u32, view: &fields::FieldView) -> FieldValue {
        self.field_value_in(&self.field_snapshot, source, view)
    }

    pub(crate) fn field_value_in(&self, snapshot: &FieldSnapshot, source: u32, view: &fields::FieldView) -> FieldValue {
        let changed = snapshot.get(&(source, view.name.clone(), fields::class(&view.kind))).map(|s| &**s).filter(|s| fields::kind_matches(&view.kind, &s.value));
        match changed.or_else(|| self.original_of(source, view)) {
            Some(stored) => fields::effective(view, stored),
            // Dosyadaki ham durum adı bu kutunun açık durumuyla karşılaştırılır.
            None => fields::effective(view, &Stored::plain(view.value.clone())),
        }
    }

    /// Yazımın tabanı: normalde birincil kaynak. Bütün sayfalar bu belgenin tek bir eski sürümünden geliyorsa (bellekteki yedek ya da
    /// Farklı kaydet'ten önceki dosya; `Source::lineage`) o kaynak taban olur; ilgisiz bir dosyadan eklenen sayfalar taban olmaz; böylece
    /// geri alındıktan sonra da alanlar kaybolmaz. Karışık sayfalarda (başka dosyadan sayfa eklenmiş) birincil kalır (K1); yalnız listede silinmiş
    /// bir kopya (`lineage` ve Sil kaydı olan kaynak) varsa taban o kopyadır (silinmemiş özgün sayfalar tabanda kalmasın). Kayıt, bölme ve
    /// alan kilidi aynı kuralı kullanır. Bekleyen düzeltme kutusu da düzeltilmiş kaynağı gösterir.
    pub(crate) fn base_source(&self, pages: &[PageRef]) -> u32 {
        match pages.first() {
            Some(first) if pages.iter().all(|r| r.source == first.source) && self.sources.get(first.source as usize).is_some_and(|s| s.lineage) => first.source,
            // Karma listede (başka dosyadan sayfa eklenmiş) silinmiş kopya taban olur; yoksa birincil kaynağın silinmemiş sayfaları tabanda kalırdı.
            _ => {
                let mut lineage = pages.iter().map(|p| p.source).filter(|s| self.sources.get(*s as usize).is_some_and(|src| src.lineage));
                let redacted = lineage.clone().find(|s| self.applied.iter().any(|a| a.page.0 == *s));
                redacted.or_else(|| {
                    let edited: HashSet<_> = self.mark_snapshot.iter().filter_map(|(&(source, _), marks)| {
                        marks.iter().any(|p| crate::marks_write::is_bake_box(&p.mark)).then_some(source)
                    }).collect();
                    lineage.find(|s| self.corrected_sources.contains(s) || edited.contains(s))
                }).or_else(|| self.ocr_source_in(self.primary as u32, pages)).unwrap_or(self.primary as u32)
            }
        }
    }

    fn ocr_source_in(&self, origin: u32, pages: &[PageRef]) -> Option<u32> {
        pages.iter().find_map(|r| {
            (self.sources.get(r.source as usize)?.ocr_origin == Some(origin)).then_some(r.source)
        })
    }

    /// Yazılan sayfalardan en az biri Sil kaydına sahipse kayıtlar (yoksa `None`).
    pub(crate) fn pending_redactions(&self, pages: &[PageRef]) -> Option<Arc<Vec<crate::drafts::Applied>>> {
        let keys: HashSet<MarkPage> = pages.iter().map(|r| (r.source, r.page)).collect();
        self.redactions_where(|a| keys.contains(&a.page))
    }

    /// Dışa aktarmada yazılan sayfaların kaynakları ve belge bilgisini veren taban denetlenir.
    pub(crate) fn source_redactions(&self, pages: &[PageRef]) -> Option<Arc<Vec<crate::drafts::Applied>>> {
        let sources: HashSet<u32> = pages.iter().map(|r| r.source).collect();
        let base = self.base_source(pages);
        self.redactions_where(|a| sources.contains(&a.page.0) || self.same_metadata_source(base, a.page.0))
    }

    pub(crate) fn same_metadata_source(&self, a: u32, b: u32) -> bool {
        // Sil kopyası, özgün kaynağın yolunu ve belge bilgisini taşır.
        self.sources[a as usize].path == self.sources[b as usize].path
    }

    fn redactions_where(&self, f: impl Fn(&crate::drafts::Applied) -> bool) -> Option<Arc<Vec<crate::drafts::Applied>>> {
        let mine: Vec<_> = self.applied.iter().filter(|a| f(a)).collect();
        match mine.len() {
            0 => None,
            n if n == self.applied.len() => Some(Arc::clone(&self.applied)),
            _ => Some(Arc::new(mine.into_iter().cloned().collect())),
        }
    }

    /// Kayıttan sonra listedeki sayfaların taslakları: (eski anahtar, yeni sayfa sırası, taslaklar, sayfanın ikinci ve sonraki kopyası mı).
    fn draft_moves(&self) -> Vec<DraftMove> {
        let mut seen = HashSet::new();
        self.list.iter().enumerate().filter_map(|(i, r)| {
            let key = (r.source, r.page);
            Some((key, i as u32, Arc::clone(self.drafts.get(&key)?), !seen.insert(key)))
        }).collect()
    }

    /// Taslaklar kaydedilen dosyanın (yeni birincil kaynak) sayfalarına taşınır; eski listedeki anahtarlar düşer. Kayıtta ayrı sayfa olan
    /// ikinci ve sonraki kopya taslakları yeni kimlik alır (kimlikler tekil kalır). `reused`: yeni dosya eski birincil kaynağın yuvasını
    /// aldı (yedeğe yer yoktu); o yuvanın bütün eski anahtarları artık başka sayfaları gösterir ve düşer.
    fn apply_draft_moves(&mut self, moves: Vec<DraftMove>, reused: bool) {
        if self.drafts.is_empty() {
            return;
        }
        let ns = self.primary as u32;
        let mut map = (*self.drafts).clone();
        for (key, ..) in &moves {
            map.remove(key);
        }
        if reused {
            map.retain(|k, _| k.0 != ns);
        }
        for (_, i, drafts, copy) in moves {
            let drafts = if copy {
                Arc::new(drafts.iter().map(|d| {
                    self.next_draft += 1;
                    crate::drafts::Draft { id: crate::drafts::DraftId(self.next_draft), ..*d }
                }).collect())
            } else {
                drafts
            };
            // Sayfa dönüşü görünümde gerekir; okunamazsa taslak yine de taşınır (görünüm o sayfa için boş kalır).
            let _ = self.load_marks((ns, i));
            map.insert((ns, i), drafts);
        }
        self.drafts = Arc::new(map);
    }

    /// Başka belgeden gelen ya da sayfa listesinde ikinci kez geçen sayfanın alanları kayıtta düşer (K1): doldurulamaz.
    fn fields_dropped_on_save(&self, index: u32, page: PageRef) -> bool {
        // Kayıttaki taban seçimiyle (`produce::base_source`) aynı kural: bütün sayfalar tek bir sürümden (birincil ya da onun `lineage`
        // kopyası, ör. silinmiş kopya) geliyorsa o sürüm tabandır ve alanları korunur; karışık listede (ilgisiz eklenen sayfa) taban
        // birincildir ve başka sürümden gelen sayfaların alanları kayıtta düşer.
        let base = self.base_source(&self.list);
        page.source != base
            || self.list.iter().take(index as usize).any(|r| r.source == page.source && r.page == page.page)
    }

    fn field_views(&self, index: u32, page: PageRef) -> FieldsResult {
        let key = (page.source, page.page);
        let size = self.sources[page.source as usize].sizes[page.page as usize];
        let locked = self.fields_dropped_on_save(index, page);
        let fields = self.field_store.file.get(&key).map(|list| {
            list.iter().map(|f| fields::FieldView {
                rect: rotate_rect(f.rect, size, page.rotation),
                value: self.field_value(page.source, f),
                readonly: f.readonly || locked,
                tab: if locked { u32::MAX } else { f.tab },
                ..f.clone()
            }).collect()
        });
        FieldsResult { fields: fields.unwrap_or_default(), skipped: self.field_store.skipped.contains(&key) }
    }

    /// Sayfanın form alanları (ekran koordinatlarında, geçerli değerleriyle); geçmişe adım eklemez.
    pub fn fields(&mut self, index: u32) -> Result<FieldsResult, CoreError> {
        let page = self.page_ref(index)?;
        let key = (page.source, page.page);
        self.load_fields(key)?;
        // Seçenek düğmesinin seçili kutusu için grup dizini gerekir; başka alan türleri dizin kurdurmaz.
        if self.field_store.file[&key].iter().any(|f| matches!(f.kind, fields::FieldKind::Radio { .. })) {
            self.ensure_index(page.source);
        }
        Ok(self.field_views(index, page))
    }

    #[cfg(test)] // uygulama her zaman (ad, tür) doğrulamalı `set_field_expect` kullanır; testler kısa yolu kullanır
    pub fn set_field(&mut self, index: u32, obj: i32, value: FieldValue) -> Result<SetFieldResult, CoreError> {
        self.set_field_expect(index, obj, value, None)
    }

    /// `expect`: arayüzün bildiği (tam ad, tür sınıfı). Bu numaradaki alan o değilse (kayıt nesneleri yeniden numaralamış olabilir)
    /// başka bir alana yazmak yerine `FieldNotFound` döner.
    pub fn set_field_expect(&mut self, index: u32, obj: i32, value: FieldValue, expect: Option<(&str, u8)>) -> Result<SetFieldResult, CoreError> {
        let page = self.page_ref(index)?;
        let key = (page.source, page.page);
        self.load_fields(key)?;
        self.ensure_index(page.source);
        let mut field = self.field_store.file[&key].iter().find(|f| f.obj == obj).ok_or(CoreError::FieldNotFound)?.clone();
        if expect.is_some_and(|(name, class)| field.name != name || fields::class(&field.kind) != class) {
            return Err(CoreError::FieldNotFound);
        }
        field.readonly |= self.fields_dropped_on_save(index, page);
        // Denetim, kutunun kendi görünen değeriyle yapılır (seçili olmayan kutuya "kapat" değişiklik değildir).
        let file_value = field.value.clone();
        let current = self.field_value(page.source, &field);
        field.value = current.clone();
        let new = fields::check(&field, value)?.filter(|v| *v != current);
        if let Some(new) = new {
            let stored = fields::stored_for(&field, new);
            let original = self.original_of(page.source, &field).cloned().unwrap_or_else(|| Stored::plain(file_value));
            let mut snapshot = (*self.field_snapshot).clone();
            let name = (page.source, field.name.clone(), fields::class(&field.kind));
            if stored == original {
                snapshot.remove(&name);
            } else {
                snapshot.insert(name, Arc::new(stored));
            }
            self.history.push(self.state());
            self.set_field_snapshot(Arc::new(snapshot));
            // Dizin kurulamadıysa bile düzenlenen sayfa yeniden çizilsin.
            self.rev_counter += 1;
            self.field_rev.insert(key, self.rev_counter);
            // Geçmiş sınırı aşınca en eski adım düşer; yalnız onun tuttuğu görseller bırakılır (`apply_mark` gibi).
            self.release_unreferenced();
        }
        // shortcut: yedek bütçesi (`backup_limit`) alan adımlarında zorlanmaz; değerler en çok 10.000 karakter ve geçmişte `Arc` ile paylaşılır.
        Ok(SetFieldResult { info: self.info(), fields: self.field_views(index, page).fields, dropped_history: false })
    }

    /// Eklemeleri değişen her sayfaya yeni sürüm verir (yalnız o sayfaların anahtarı değişir).
    pub(crate) fn set_snapshot(&mut self, new: Arc<MarkSnapshot>) {
        let keys: Vec<MarkPage> = self.mark_snapshot.keys().chain(new.keys()).copied().collect();
        for key in keys {
            let same = match (self.mark_snapshot.get(&key), new.get(&key)) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            };
            if !same {
                self.rev_counter += 1;
                self.mark_rev.insert(key, self.rev_counter);
            }
        }
        self.mark_snapshot = new;
    }

    pub fn info(&self) -> DocInfo {
        let field_pages = self.field_pages();
        // Tek geçişte: formlu belgede sayfanın ikinci ve sonraki kopyaları ayrı anahtar alır.
        let form = fields_read::has_form(&self.sources[self.primary].doc);
        let mut seen = HashSet::new();
        let keys: Vec<_> = self.list.iter().map(|r| self.key_of(form && !seen.insert((r.source, r.page)), r)).collect();
        let mut render_keys = keys.clone();
        let (info, layout) = self.page_info_for_render(true);
        if info.has_overlay() || info.foreign_removal {
            use std::fmt::Write;
            for (i, (key, &uid)) in render_keys.iter_mut().zip(&self.page_uids).enumerate() {
                let overlay = layout.at(i, uid);
                if overlay.is_empty() && !info.foreign_removal {
                    continue;
                }
                let _ = write!(key, ":p{}", self.page_info_revision);
                for count in [overlay.numbers, overlay.header_footer] {
                    match count {
                        Some(c) => { let _ = write!(key, ".{}.{}", c.ordinal, c.total); }
                        None => key.push_str(".-"),
                    }
                }
                key.push(if overlay.watermark { 'w' } else { '-' });
            }
        }
        DocInfo {
            page_count: self.list.len() as u32,
            pages: self.list.iter().map(|r| self.display_size(r)).collect(),
            keys,
            render_keys,
            page_uids: self.page_uids.clone(),
            signed: self.signed,
            can_undo: self.history.can_undo(),
            can_redo: self.history.can_redo(),
            has_marks: self.list.iter().any(|r| {
                self.mark_snapshot.contains_key(&(r.source, r.page))
                    || field_pages.0.contains(&(r.source, r.page))
                    || field_pages.1.contains(&r.source)
            }),
            drafts: self.draft_count(),
            redacted: self.redacted_counts().0,
            redacted_objects: self.redacted_counts().1,
            encrypted: self.encryption_policy.state.is_some(),
            user_password_required: self.encryption_policy.password_required,
            permissions: self.encryption_policy.state.as_ref().map_or_else(Default::default, EncryptionState::permissions),
        }
    }

    fn new_page_uid(&mut self) -> PageUid {
        let uid = PageUid(self.next_page_uid);
        self.next_page_uid += 1;
        uid
    }

    fn uids_for_refs(&self, pages: &[PageRef]) -> Vec<Option<PageUid>> {
        let mut unused = HashMap::<_, std::collections::VecDeque<_>>::new();
        for (page, &uid) in self.list.iter().zip(&self.page_uids) {
            unused.entry((page.source, page.page)).or_default().push_back(uid);
        }
        pages.iter().map(|p| unused.get_mut(&(p.source, p.page)).and_then(|ids| ids.pop_front())).collect()
    }

    pub fn apply(&mut self, pages: Vec<PageRef>) -> Result<DocInfo, CoreError> {
        let uids = self.uids_for_refs(&pages);
        self.apply_with_uids(pages, uids)
    }

    /// Yazılan dosyanın `i`. sayfası `pages[i]`dir: okunan metin yeni kaynağa taşınır. İçeriği kayıtta değişen sayfa (silme,
    /// sayfa bilgisi, sayfaya basılan ekleme) taşınmaz, yeniden okunur. Kaynaklar henüz eski olmalıdır.
    pub(crate) fn carry_read_text(&mut self, pages: &[PageRef], new_uid: u64) {
        // Sayfa bilgisi sırası listeye göredir: başka bir listeyle yazımda hiçbir şey taşınmaz.
        if pages != self.list || self.page_info.foreign_removal {
            return;
        }
        for (i, r) in pages.iter().enumerate() {
            let source = &self.sources[r.source as usize];
            if source.page_info_settings.is_some() || self.page_overlay(Some(i), false).is_some()
                || self.applied.iter().any(|a| a.page == (r.source, r.page))
                || self.mark_snapshot.contains_key(&(r.source, r.page))
            {
                continue;
            }
            // Kayıt görünüm dönüşünü sayfaya işler: yeni sayfanın çerçevesi aynı, dönüşü 0.
            if let Some(lines) = self.read_text.get(&(source.uid, r.page, r.rotation)).cloned() {
                self.read_text.insert((new_uid, i as u32, 0), lines);
            }
        }
    }

    pub(crate) fn replace_written_pages(&mut self, pages: &[PageRef], source: u32, count: u32) {
        if pages != self.list || pages.len() != count as usize {
            let uids = self.uids_for_refs(pages);
            self.page_uids = (0..count as usize).map(|i| uids.get(i).copied().flatten()
                .unwrap_or_else(|| self.new_page_uid())).collect();
            self.retain_page_info_pages();
        }
        self.list = identity(source, count);
    }

    pub fn apply_with_uids(&mut self, pages: Vec<PageRef>, uids: Vec<Option<PageUid>>) -> Result<DocInfo, CoreError> {
        let valid = !pages.is_empty()
            && pages.iter().all(|r| {
                matches!(r.rotation, 0 | 90 | 180 | 270)
                    && self.sources.get(r.source as usize).is_some_and(|s| (r.page as usize) < s.sizes.len())
            });
        if !valid {
            return Err(CoreError::InvalidPages);
        }
        let existing: HashMap<_, _> = self.page_uids.iter().zip(&self.list).collect();
        let mut used = HashSet::new();
        if pages.len() != uids.len() || pages.iter().zip(&uids).any(|(page, uid)| {
            uid.is_some_and(|uid| !used.insert(uid) || existing.get(&uid).is_none_or(|old| (old.source, old.page) != (page.source, page.page)))
        }) {
            return Err(CoreError::InvalidPages);
        }
        let removed = used.len() != self.page_uids.len();
        self.history.push(self.state());
        self.list = pages;
        self.page_uids = uids.into_iter().map(|uid| uid.unwrap_or_else(|| self.new_page_uid())).collect();
        if removed {
            self.retain_page_info_pages();
        } else {
            self.refresh_page_info_layout();
        }
        self.release_unreferenced();
        self.prune_temp();
        Ok(self.info())
    }

    pub fn undo(&mut self) -> Option<DocInfo> {
        let prev = self.history.undo(self.state())?;
        self.list = prev.pages;
        self.page_uids = prev.page_uids;
        self.restore_page_info(prev.page_info);
        self.set_snapshot(prev.marks);
        self.set_field_snapshot(prev.fields);
        self.drafts = prev.drafts;
        self.applied = prev.applied;
        self.corrected_sources = prev.corrected_sources;
        self.prune_temp();
        Some(self.info())
    }

    pub fn redo(&mut self) -> Option<DocInfo> {
        let next = self.history.redo(self.state())?;
        self.list = next.pages;
        self.page_uids = next.page_uids;
        self.restore_page_info(next.page_info);
        self.set_snapshot(next.marks);
        self.set_field_snapshot(next.fields);
        self.drafts = next.drafts;
        self.applied = next.applied;
        self.corrected_sources = next.corrected_sources;
        self.prune_temp();
        Some(self.info())
    }

    pub fn page_info(&self) -> &PageInfo {
        &self.page_info
    }

    fn load_file_page_info(&mut self) {
        let source = &mut self.sources[self.primary];
        let read = crate::page_info_read::read(&source.doc, &self.page_uids, &mut self.mark_store);
        let (info, settings) = read.map_or_else(
            || (PageInfo::default(), None),
            |(info, settings)| (info, Some(settings)),
        );
        source.page_info_settings = settings;
        self.restore_page_info(Arc::new(info));
    }

    fn page_info_output(&self, indexes: impl Iterator<Item = Option<usize>>, freeze: bool) -> Option<Box<PageInfoOutput>> {
        (self.page_info.has_overlay() || self.page_info.foreign_removal
            || self.sources.iter().any(|source| source.page_info_settings.is_some()))
            .then(|| Box::new(PageInfoOutput::new(&self.page_info, &self.page_uids, &indexes.collect::<Vec<_>>(), freeze)))
    }

    fn retain_page_info_pages(&mut self) {
        if self.page_info.has_overlay() {
            let present = self.page_uids.iter().copied().collect();
            Arc::make_mut(&mut self.page_info).retain_pages(&present);
        }
        self.refresh_page_info_layout();
    }

    fn refresh_page_info_layout(&mut self) {
        self.page_info_layout = Layout::new(&self.page_info, &self.page_uids);
        self.preview_layout = self.page_info_preview.as_ref()
            .map_or_else(Layout::default, |info| Layout::new(info, &self.page_uids));
        self.retain_watermark_preview();
    }

    fn retain_watermark_preview(&mut self) {
        let active = self.page_info_for_render(true).0.image();
        let cached = self.mark_store.watermark_preview.get_mut();
        if cached.as_ref().is_some_and(|cached| Some(cached.id) != active) {
            *cached = None;
        }
    }

    fn restore_page_info(&mut self, info: Arc<PageInfo>) {
        if !Arc::ptr_eq(&self.page_info, &info) {
            self.page_info_revision += 1;
        }
        self.page_info = info;
        self.refresh_page_info_layout();
    }

    fn page_info_for_render(&self, preview: bool) -> (&PageInfo, &Layout) {
        match (preview, &self.page_info_preview) {
            (true, Some(info)) => (info, &self.preview_layout),
            _ => (&self.page_info, &self.page_info_layout),
        }
    }

    fn page_overlay(&self, index: Option<usize>, preview: bool) -> Option<(&PageInfo, OnPage)> {
        let (info, layout) = self.page_info_for_render(preview);
        if !info.has_overlay() {
            return None;
        }
        let i = index?;
        let overlay = layout.at(i, *self.page_uids.get(i)?);
        (!overlay.is_empty()).then_some((info, overlay))
    }

    pub fn set_page_info(&mut self, info: PageInfo) -> Result<(), CoreError> {
        self.set_page_info_at(info, None)
    }

    // IPC sıraya henüz girmemiş önizlemeleri de nesil ile geçersiz kılar.
    pub fn set_page_info_at(&mut self, mut info: PageInfo, generation: Option<u64>) -> Result<(), CoreError> {
        info.normalize_blank_header_footer();
        info.validate(&self.page_uids, |id| self.mark_store.images.contains_key(&id))?;
        if info.foreign_removal && !self.page_info.foreign_removal && !self.has_foreign_watermark() {
            return Err(CoreError::ForeignWatermarkNotFound);
        }
        self.history.push(self.state());
        if let Some(id) = info.image() {
            self.mark_store.unplaced.remove(&id);
        }
        self.page_info = Arc::new(info);
        self.page_info_generation = generation.max(self.page_info_generation);
        self.page_info_preview = None;
        self.page_info_revision += 1;
        self.refresh_page_info_layout();
        self.release_unreferenced();
        while self.backup_bytes().saturating_add(self.image_bytes(&self.referenced_images())) > self.backup_limit
            && self.history.drop_oldest()
        {
            self.release_unreferenced();
        }
        Ok(())
    }

    fn has_foreign_watermark(&self) -> bool {
        let mut seen = HashSet::new();
        self.list.iter().filter(|r| seen.insert((r.source, r.page))).any(|r| {
            let source = &self.sources[r.source as usize];
            (|| {
                let pdf = mupdf::pdf::PdfDocument::try_from(source.doc.inner.clone())?;
                crate::page_info_read::has_foreign(&pdf, &pdf.find_page(r.page as i32)?)
            })().unwrap_or(false)
        })
    }

    pub fn set_page_info_preview(&mut self, mut info: PageInfo, generation: u64) -> Result<(), CoreError> {
        if self.page_info_generation.is_some_and(|latest| generation <= latest) {
            return Ok(());
        }
        info.normalize_blank_header_footer();
        info.validate(&self.page_uids, |id| self.mark_store.images.contains_key(&id))?;
        self.page_info_generation = Some(generation);
        self.page_info_preview = Some(info);
        self.page_info_revision += 1;
        self.refresh_page_info_layout();
        self.release_unreferenced();
        Ok(())
    }

    pub fn clear_page_info_preview(&mut self, generation: u64) {
        if self.page_info_generation.is_some_and(|latest| generation < latest) {
            return;
        }
        self.page_info_generation = Some(generation);
        if self.page_info_preview.take().is_some() {
            self.page_info_revision += 1;
            self.preview_layout = Layout::default();
            self.retain_watermark_preview();
            self.release_unreferenced();
        }
    }

    pub fn marks(&mut self, index: u32) -> Result<MarksResult, CoreError> {
        let page = self.page_ref(index)?;
        let key = (page.source, page.page);
        self.load_marks(key)?;
        Ok(MarksResult {
            marks: self.mark_views(page),
            skipped: self.mark_store.skipped.contains(&key) || self.mark_store.draw_failed.borrow().contains(&key),
        })
    }

    pub fn apply_mark(&mut self, index: u32, op: MarkOpView) -> Result<ApplyMarkResult, CoreError> {
        let page = self.page_ref(index)?;
        let key = (page.source, page.page);
        self.load_marks(key)?;
        let mut marks = self.page_marks(key).to_vec();
        let (size, rotation) = self.mark_geometry(page);
        let to_page = |mark: &mut Mark| {
            mark.rotate(rotated(size, rotation), (360 - rotation) % 360);
        };
        let position = |id| {
            marks.iter().position(|mark| mark.id == id)
                .ok_or(CoreError::MarkNotFound)
        };
        let mut placed_image = None;
        let mut went_behind = None;
        let mut font_warning = None;
        let edit = match op {
            MarkOp::Add(mut mark) => {
                if let Mark::TextBox { bake, .. } = &mut mark {
                    *bake = false;
                }
                mark.validate()?;
                to_page(&mut mark);
                if let Mark::Note { created, .. } = &mut mark {
                    *created = crate::render::marks_draw::pdf_date_now();
                }
                // Dik duran nesne, oluşturulduğu görünümün toplam dönüşünü saklar.
                mark.set_upright(rotation);
                self.fit_text_box(&mut mark);
                placed_image = self.check_image(&mark)?;
                font_warning = self.fonts.borrow_mut().original_warning(&mark);
                marks.push(PlacedMark { id: self.mark_store.next_mark(), origin: Origin::New, mark, font_replaced: None, correction_font: None, view_rotation: 0, behind: false });
                true
            }
            MarkOp::Update(id, mut mark) => {
                let i = position(id)?;
                let bake = crate::marks_write::is_bake_box(&marks[i].mark);
                if bake && matches!(&mark, Mark::TextBox { size, .. } if !(4. ..=144.).contains(size)) {
                    return Err(CoreError::EditRefused(crate::EditRefusal::SizeOutOfRange));
                }
                mark.validate()?;
                if !marks[i].mark.same_variant(&mark) {
                    return Err(CoreError::InvalidMark);
                }
                if let (Mark::TextBox { bake, .. }, Mark::TextBox { bake: existing, .. }) = (&mut mark, &marks[i].mark) {
                    *bake = *existing;
                }
                to_page(&mut mark);
                if let Some(upright) = marks[i].mark.upright() {
                    mark.set_upright(upright);
                }
                let keep = if bake {
                    let Mark::TextBox { text: old, rect: old_rect, .. } = &marks[i].mark else { unreachable!() };
                    let Mark::TextBox { rect, .. } = &mark else { unreachable!() };
                    let grow = rect.w == old_rect.w && rect.h == old_rect.h
                        && text_layout_changed(&marks[i].mark, &mark);
                    let anchor = crate::edit_line::CorrectionAnchor::Update(&marks[i].mark);
                    self.prepare_correction_box(page, &mut mark, old, anchor, grow)?
                } else {
                    if text_layout_changed(&marks[i].mark, &mark) {
                        self.fit_text_box(&mut mark);
                    }
                    true
                };
                if keep {
                    placed_image = self.check_image(&mark)?;
                    let changed = marks[i].mark != mark;
                    if changed {
                        font_warning = self.fonts.borrow_mut().original_warning(&mark);
                    }
                    if matches!((&marks[i].mark, &mark), (Mark::TextBox { font: old, .. }, Mark::TextBox { font: new, .. }) if old != new) {
                        marks[i].font_replaced = None;
                    }
                    marks[i].mark = mark;
                    changed
                } else {
                    marks.remove(i);
                    true
                }
            }
            MarkOp::Delete(id) => {
                marks.remove(position(id)?);
                true
            }
            MarkOp::Raise(id) => {
                let i = position(id)?;
                let layer = |m: &PlacedMark| matches!(m.mark, Mark::Image { .. } | Mark::Signature { .. });
                if marks[i].behind {
                    // Sayfanın arkasından çıkar; arka duran diğerlerinin hemen üstünde (en alt görünür) kalır.
                    let mut item = marks.remove(i);
                    item.behind = false;
                    let at = marks.iter().rposition(|m| m.behind).map_or(i, |p| p + 1);
                    marks.insert(at, item);
                    true
                } else {
                    // Görsel/imza katmanı ile açıklama katmanı ayrı sıralanır.
                    match (i + 1..marks.len()).find(|&j| layer(&marks[j]) == layer(&marks[i])) {
                        Some(j) => {
                            marks.swap(i, j);
                            true
                        }
                        None => false,
                    }
                }
            }
            MarkOp::Lower(id) => {
                let i = position(id)?;
                let layer = |m: &PlacedMark| matches!(m.mark, Mark::Image { .. } | Mark::Signature { .. });
                if marks[i].behind {
                    false
                } else {
                    // Değişmez: arkadaki görseller listede görünür olanlardan önce gelir.
                    match (0..i).rev().find(|&j| layer(&marks[j]) == layer(&marks[i]) && !marks[j].behind) {
                        Some(j) => {
                            marks.swap(i, j);
                            true
                        }
                        None if layer(&marks[i]) => {
                            marks[i].behind = true;
                            went_behind = Some(marks[i].clone());
                            true
                        }
                        None => false,
                    }
                }
            }
        };
        let mut dropped_history = false;
        if edit {
            if let Some(id) = placed_image {
                self.mark_store.unplaced.remove(&id);
            }
            self.history.push(self.state());
            let mut snapshot = (*self.mark_snapshot).clone();
            if marks == self.mark_store.file[&key] {
                snapshot.remove(&key);
            } else {
                snapshot.insert(key, Arc::new(marks));
            }
            self.set_snapshot(Arc::new(snapshot));
            self.release_unreferenced();
            while self.backup_bytes().saturating_add(self.image_bytes(&self.referenced_images())) > self.backup_limit
                && self.history.drop_oldest()
            {
                dropped_history = true;
                self.release_unreferenced();
            }
        }
        let behind_hidden = went_behind.is_some_and(|placed| self.behind_hidden(page, &placed));
        Ok(ApplyMarkResult { info: self.info(), marks: self.mark_views(page), dropped_history, behind_hidden, font_warning })
    }

    /// Sayfanın arkasına gönderilen görsel görünmüyor mu? Yalnız görselin dikdörtgeni (kırpılmış) küçük çözünürlükte,
    /// görselle ve görselsiz çizilip karşılaştırılır; tam sayfa rasterlama yapılmaz.
    fn behind_hidden(&self, page: PageRef, placed: &PlacedMark) -> bool {
        let (size, rotation) = self.mark_geometry(page);
        let mut view = placed.mark.clone();
        view.rotate(size, rotation);
        let (Mark::Image { rect, .. } | Mark::Signature { rect, .. }) = view else { return false };
        let pixels = |marks: &[PlacedMark]| {
            let (list, ctm, _, failed) = self.marked_list(page, 0.5, Some(marks), true, false, &Shown::default(), None, false).ok()?;
            let area = mupdf::Rect::new(rect.x, rect.y, rect.x + rect.w, rect.y + rect.h).transform(&ctm).round();
            let bounds = list.bounds().transform(&ctm).round();
            let area = mupdf::IRect::new(area.x0.max(bounds.x0), area.y0.max(bounds.y0), area.x1.min(bounds.x1), area.y1.min(bounds.y1));
            if area.is_empty() || failed != 0 {
                return None;
            }
            let mut pix = mupdf::Pixmap::new_with_rect(&mupdf::Colorspace::device_rgb(), area, false).ok()?;
            pix.clear_with(255).ok()?;
            let device = mupdf::Device::from_pixmap_with_clip(&pix, area).ok()?;
            list.run(&device, &ctm, mupdf::Rect::from(area)).ok()?;
            drop(device);
            Some(pix.samples().to_vec())
        };
        match (pixels(std::slice::from_ref(placed)), pixels(&[])) {
            (Some(with), Some(without)) => with.len() == without.len() && with.iter().zip(&without).all(|(a, b)| a.abs_diff(*b) <= 8),
            _ => false,
        }
    }

    pub fn add_image(&mut self, bytes: Vec<u8>) -> Result<(ImageId, SizePt), CoreError> {
        self.mark_store.add_image(bytes, self.page_info_preview.as_ref().and_then(PageInfo::image))
    }

    /// Yazılacak bekleyen eklemeler (yoksa `None`).
    fn pending_snapshot(&self) -> Option<Arc<MarkSnapshot>> {
        (!self.mark_snapshot.is_empty()).then(|| Arc::clone(&self.mark_snapshot))
    }

    /// Yazılacak bekleyen alan değerleri (yoksa `None`).
    pub(crate) fn pending_fields(&self) -> Option<Arc<FieldSnapshot>> {
        (!self.field_snapshot.is_empty()).then(|| Arc::clone(&self.field_snapshot))
    }

    fn forget_file_fields(&mut self, source: u32) {
        self.field_store.forget_source(source);
    }

    pub(crate) fn state(&self) -> State {
        State { pages: self.list.clone(), page_uids: self.page_uids.clone(), page_info: Arc::clone(&self.page_info), marks: Arc::clone(&self.mark_snapshot), fields: Arc::clone(&self.field_snapshot), drafts: Arc::clone(&self.drafts), applied: Arc::clone(&self.applied), corrected_sources: Arc::clone(&self.corrected_sources) }
    }

    /// Metin kutusunun yüksekliği (nesnenin kendi dik çerçevesinde) metne yetmiyorsa büyütülür; metin kesilmez.
    fn fit_text_box(&self, mark: &mut Mark) {
        let Mark::TextBox { rect, text, font, original, size, bold, italic, upright, .. } = mark else { return };
        let (width, height) = if *upright % 180 == 90 { (rect.h, rect.w) } else { (rect.w, rect.h) };
        let face = crate::render::marks_draw::Face(*font, *bold, *italic);
        let Ok(needed) = crate::render::marks_draw::needed_height(&mut self.fonts.borrow_mut(), text, face, original.as_deref(), *size, width) else {
            return;
        };
        let delta = needed.min(14_400.) - height;
        if delta <= 0.01 {
            return;
        }
        // Dik çerçevenin üst kenarı sabit kalır; büyüme çerçevenin aşağısına doğrudur.
        match *upright % 360 {
            0 => rect.h += delta,
            180 => {
                rect.y -= delta;
                rect.h += delta;
            }
            90 => rect.w += delta,
            _ => {
                rect.x -= delta;
                rect.w += delta;
            }
        }
    }

    fn check_image(&self, mark: &Mark) -> Result<Option<ImageId>, CoreError> {
        let image = mark.image();
        if image.is_some_and(|id| !self.mark_store.images.contains_key(&id)) {
            return Err(CoreError::ImageInvalid);
        }
        Ok(image)
    }

    pub(crate) fn load_marks(&mut self, key: MarkPage) -> Result<(), CoreError> {
        if self.mark_store.loaded.contains(&key) {
            return Ok(());
        }
        let source = &self.sources[key.0 as usize];
        let read = marks_read::read(&source.doc, key.1, source.sizes[key.1 as usize])?;
        let pending = self.mark_snapshot.get(&key);
        let mut replaced = read.replaced;
        let marks = read.marks.into_iter().map(|(obj, mark)| {
            let origin = Origin::File { obj };
            let font_replaced = replaced.remove(&obj);
            // Kayıttan taşınan bir açıklama ilk okumada eski kimliğini korur.
            let id = pending.and_then(|marks| marks.iter().find(|placed| placed.origin == origin))
                .map_or_else(|| self.mark_store.next_mark(), |placed| placed.id);
            PlacedMark { id, origin, mark, font_replaced, correction_font: None, view_rotation: 0, behind: false }
        }).collect();
        self.mark_store.file.insert(key, marks);
        self.mark_store.rotations.insert(key, read.rotation);
        self.mark_store.loaded.insert(key);
        if read.skipped {
            self.mark_store.skipped.insert(key);
        }
        Ok(())
    }

    pub(crate) fn mark_geometry(&self, page: PageRef) -> (SizePt, u16) {
        let source_rotation = self.mark_store.rotations[&(page.source, page.page)];
        let size = self.sources[page.source as usize].sizes[page.page as usize];
        (rotated(size, source_rotation), (source_rotation + page.rotation) % 360)
    }

    pub(crate) fn page_marks(&self, key: MarkPage) -> &[PlacedMark] {
        self.mark_snapshot.get(&key).map(|marks| marks.as_slice())
            .or_else(|| self.mark_store.file.get(&key).map(Vec::as_slice))
            .unwrap_or_default()
    }

    fn mark_views(&self, page: PageRef) -> Vec<MarkView> {
        let (size, rotation) = self.mark_geometry(page);
        self.page_marks((page.source, page.page)).iter().cloned().map(|mut placed| {
            if let Mark::TextBox { upright, .. } = &placed.mark {
                placed.view_rotation = (rotation + 360 - upright % 360) % 360;
            }
            placed.mark.rotate(size, rotation);
            placed
        }).collect()
    }

    pub(crate) fn referenced_images(&self) -> HashSet<ImageId> {
        let mut ids = HashSet::new();
        if self.mark_store.images.is_empty() {
            return ids;
        }
        let pages: HashSet<_> = self.list.iter().chain(self.history.pages()).map(|r| (r.source, r.page)).collect();
        let mut seen = HashSet::new();
        for snapshot in std::iter::once(&self.mark_snapshot).chain(self.history.steps().map(|state| &state.marks)) {
            if seen.insert(Arc::as_ptr(snapshot)) {
                ids.extend(snapshot.iter().filter(|(key, _)| pages.contains(key))
                    .flat_map(|(_, marks)| marks.iter().filter_map(|placed| placed.mark.image())));
            }
        }
        ids.extend(self.page_info.image());
        ids.extend(self.page_info_preview.as_ref().and_then(PageInfo::image));
        ids.extend(self.history.steps().filter_map(|state| state.page_info.image()));
        ids
    }

    pub(crate) fn image_bytes(&self, ids: &HashSet<ImageId>) -> u64 {
        ids.iter().filter_map(|id| self.mark_store.images.get(id)).map(|image| image.bytes.len() as u64).sum()
    }

    fn pending_marks(&self, pages: &[PageRef]) -> Vec<PendingMarks> {
        pages.iter().enumerate().filter_map(|(index, page)| {
            let key = (page.source, page.page);
            let marks = Arc::clone(self.mark_snapshot.get(&key)?);
            let objects = if marks.iter().any(|m| matches!(m.origin, Origin::File { .. })) {
                marks_read::source_objects(&self.sources[key.0 as usize].doc, key.1).ok()
            } else {
                None
            };
            Some(PendingMarks { page: index as u32, marks, objects })
        }).collect()
    }

    fn forget_file_marks(&mut self, source: u32) {
        self.mark_store.file.retain(|&(s, _), _| s != source);
        self.mark_store.rotations.retain(|&(s, _), _| s != source);
        self.mark_store.loaded.retain(|&(s, _)| s != source);
        self.mark_store.skipped.retain(|&(s, _)| s != source);
    }

    fn remap_pending_marks(&mut self, pending: Vec<PendingMarks>) {
        let mut snapshot = MarkSnapshot::new();
        for PendingMarks { page, mut marks, objects } in pending {
            let key = (self.primary as u32, page);
            let new = marks_read::source_objects(&self.sources[self.primary].doc, page).ok();
            remap_origins(Arc::make_mut(&mut marks).as_mut_slice(), objects.as_deref(), new.as_deref());
            snapshot.insert(key, marks);
        }
        self.set_snapshot(Arc::new(snapshot));
    }

    pub fn page_ref(&self, index: u32) -> Result<PageRef, CoreError> {
        self.list.get(index as usize).copied().ok_or(CoreError::PageOutOfRange)
    }

    /// `screen`: ekran çizimi; not simgeleri çizilmez (küçük resim, yazdırma ve kayıt çizer).
    #[cfg(test)]
    pub fn display_list(&self, r: PageRef, scale: f32, screen: bool) -> Result<(mupdf::DisplayList, mupdf::Matrix, bool), CoreError> {
        let index = self.list.iter().position(|page| *page == r);
        self.display_list_at(r, index, scale, screen, screen)
    }

    pub(crate) fn display_list_at(&self, r: PageRef, index: Option<usize>, scale: f32, screen: bool, preview: bool) -> Result<(mupdf::DisplayList, mupdf::Matrix, bool), CoreError> {
        let overlay = self.page_overlay(index, preview);
        let foreign = self.page_info_for_render(preview).0.foreign_removal;
        if !matches!(r.rotation, 0 | 90 | 180 | 270) {
            return Err(CoreError::InvalidPages);
        }
        let s = self.sources.get(r.source as usize).ok_or(CoreError::InvalidPages)?;
        let key = (r.source, r.page);
        // Eklemesi olmayan sayfada dosyanın not açıklamaları MuPDF'in kendi çizimindedir; gizlemek için geçici sayfa yolundan geçilir.
        let file_notes = (screen && !self.mark_snapshot.contains_key(&key))
            .then(|| marks_read::source_objects(&s.doc, r.page).ok())
            .flatten()
            .filter(|objects| objects.iter().any(|(kind, _)| *kind == mupdf::pdf::PdfAnnotationType::Text))
            .and_then(|_| marks_read::read(&s.doc, r.page, s.sizes[r.page as usize]).ok())
            .map(|read| read.marks.into_iter().map(|(obj, mark)| PlacedMark { id: MarkId(0), origin: Origin::File { obj }, mark, font_replaced: None, correction_font: None, view_rotation: 0, behind: false }).collect::<Vec<_>>());
        // Değeri değişmiş alanı olmayan sayfada (formsuz ve dokunulmamış belge dahil) bu boştur ve ek iş yapılmaz.
        let marks = self.mark_snapshot.get(&key).map(|m| m.as_slice()).or(file_notes.as_deref());
        let fields = self.changed_field_items(key, marks.is_some());
        if fields.items.is_empty() {
            self.field_store.temp.borrow_mut().remove(&key);
            self.field_store.draw_failed.borrow_mut().remove(&key);
        }
        if marks.is_some() || overlay.is_some() || foreign || s.page_info_settings.is_some() {
            // Geçici sayfa kurulamazsa eklemesiz çizime düşülür; sayfa asla boş kalmaz.
            match self.marked_list(r, scale, marks, screen, preview, &fields, overlay, foreign) {
                Ok((list, ctm, downscaled, failed)) => {
                    if failed > 0 {
                        self.mark_store.draw_failed.borrow_mut().insert(key);
                    } else {
                        self.mark_store.draw_failed.borrow_mut().remove(&key);
                    }
                    return Ok((list, ctm, downscaled));
                }
                Err(_) if marks.is_some() => {
                    self.mark_store.draw_failed.borrow_mut().insert(key);
                }
                Err(_) => {}
            }
        }
        if !fields.items.is_empty() {
            if let Ok(shown) = self.fielded_list(r, scale, &fields) {
                return Ok(shown);
            }
        }
        s.doc.display_list(r.page, scale, r.rotation)
    }

    /// Bu sayfadaki, çizimde alan görünümü yazılacak kutular ve görünen değerleri: değeri değişmiş alanlar; kaynakta
    /// `/NeedAppearances true` ise (dosyadaki görünümlere güvenilmez) sayfanın bütün yazı, onay, seçenek ve liste kutuları.
    /// Değişmiş değer yoksa (ya da sayfada o adlı alan yoksa) boş: sayfa dizinden karar verilir, yüklenmez.
    /// `marked`: sayfa ekleme yolundan çiziliyor; `/NeedAppearances` kaynakta alan değişmemiş olsa da görünümlerimiz kullanılır.
    pub(crate) fn changed_field_items(&self, key: MarkPage, marked: bool) -> Shown {
        // Değişmiş değer de ekleme de yoksa dosyaya (katalog dahil) hiç bakılmaz.
        if self.field_snapshot.is_empty() && !marked {
            return Shown::default();
        }
        self.changed_items_in(&self.field_snapshot, key, marked, self.needs_appearances(key.0))
    }

    /// `changed_field_items` verilen anlık görüntüyle; `regenerate`: bütün çizilebilir kutular (kayıtta yalnız sabitleme için).
    pub(crate) fn changed_items_in(&self, snapshot: &FieldSnapshot, key: MarkPage, marked: bool, regenerate: bool) -> Shown {
        // Değişmiş değer de ekleme de yoksa dosyaya hiç bakılmaz (doğrudan çizim yolu).
        if snapshot.is_empty() && !marked {
            return Shown::default();
        }
        if snapshot.is_empty() && !regenerate {
            return Shown::default();
        }
        let named = |v: &fields::FieldView| {
            snapshot.get(&(key.0, v.name.clone(), fields::class(&v.kind))).is_some_and(|s| fields::kind_matches(&v.kind, &s.value))
        };
        let by_index = self.field_store.index.get(&key.0).is_some_and(|index| {
            snapshot.keys().any(|(source, name, class)| {
                *source == key.0 && index.pages_by_name.get(&(name.clone(), *class)).is_some_and(|pages| pages.contains(&key.1))
            })
        });
        // Dizin bu kaynağın değişen adlarını bilmiyorsa (kurulamadı) hiçbir sayfa dışarıda bırakılmaz.
        let unknown = snapshot.keys().any(|(source, name, class)| {
            *source == key.0 && !self.field_store.index.get(&key.0).is_some_and(|i| i.pages_by_name.contains_key(&(name.clone(), *class)))
        });
        let loaded = self.field_store.file.get(&key);
        if !by_index && !unknown && !loaded.is_some_and(|views| views.iter().any(named)) && !(marked && regenerate) {
            return Shown::default();
        }
        let read;
        let views: &[fields::FieldView] = match loaded {
            Some(views) => views,
            None => {
                let cached = self.field_store.unloaded.borrow().get(&key).cloned();
                read = match cached {
                    Some(views) => views,
                    None => {
                        let Ok(page) = fields_read::read_page(&self.sources[key.0 as usize].doc, key.1) else { return Shown::default() };
                        let views = std::rc::Rc::new(page.fields);
                        self.field_store.unloaded.borrow_mut().insert(key, std::rc::Rc::clone(&views));
                        views
                    }
                };
                &read
            }
        };
        let items: Vec<(fields::FieldView, FieldValue)> = views
            .iter()
            .filter(|v| named(v) || (regenerate && crate::fields_write::drawable(&v.kind)))
            .map(|v| (v.clone(), self.field_value_in(snapshot, key.0, v)))
            .collect();
        // Onay kutusu ve seçenek düğmesi grubunun değeri alanın kendi değerinden gelir (seçili kardeş başka sayfada olabilir).
        let mut groups = HashMap::new();
        for (v, _) in &items {
            let class = fields::class(&v.kind);
            if !matches!(v.kind, fields::FieldKind::Checkbox { .. } | fields::FieldKind::Radio { .. }) || groups.contains_key(&(v.name.clone(), class)) {
                continue;
            }
            let changed = snapshot.get(&(key.0, v.name.clone(), class)).map(|s| &**s).filter(|s| fields::kind_matches(&v.kind, &s.value));
            // Değişmemiş grubun özgün değeri: dizinden, o yoksa dosyadaki alan düğümünün `/V`'si (kutunun ham değeri).
            let raw = Stored::plain(v.value.clone());
            if let FieldValue::Toggle(chosen) = &changed.or_else(|| self.original_of(key.0, v)).unwrap_or(&raw).value {
                groups.insert((v.name.clone(), class), chosen.clone());
            }
        }
        Shown { items, groups, regenerate }
    }

    /// Kaynakta `/NeedAppearances true` mu (kaynak başına bir kez okunur).
    pub(crate) fn needs_appearances(&self, source: u32) -> bool {
        *self.field_store.need.borrow_mut().entry(source).or_insert_with(|| crate::fields_write::needs_appearances(&self.sources[source as usize].doc))
    }

    /// En çok bu kadar sayfanın geçici belgesi bellekte tutulur.
    const TEMP_PAGES: usize = 4;

    /// Geçici belgesi bulunan ama artık sayfa listesinde ya da değeri değişmiş alan sayfaları arasında olmayan sayfaları bırakır
    /// (sayfa işlemi, geri alma, yineleme).
    pub(crate) fn prune_temp(&self) {
        let (pages, unindexed) = self.field_pages();
        let listed: HashSet<(u32, u32, u16)> = self.list.iter().map(|r| (r.source, r.page, r.rotation)).collect();
        self.field_store.temp.borrow_mut().retain(|k, p| listed.contains(&(k.0, k.1, p.rotation)) && (pages.contains(k) || unindexed.contains(&k.0)));
    }

    /// Eklemesiz sayfa: kalıcı geçici belge (yalnız değeri değişen alanın görünümü yeniden yazılır).
    fn fielded_list(&self, r: PageRef, scale: f32, items: &Shown) -> Result<(mupdf::DisplayList, mupdf::Matrix, bool), CoreError> {
        let internal = |_| CoreError::Internal("render failed".into());
        let s = self.sources.get(r.source as usize).ok_or(CoreError::InvalidPages)?;
        if r.page as usize >= s.sizes.len() || !scale.is_finite() || scale <= 0.0 {
            return Err(CoreError::PageOutOfRange);
        }
        let key = (r.source, r.page);
        let mut cache = self.field_store.temp.borrow_mut();
        let mut aps = self.field_store.aps.borrow_mut();
        let mut faces = self.fonts.borrow_mut();
        if !cache.contains_key(&key) {
            // En az kullanılan düşer; çizilen sayfa asla.
            if cache.len() >= Self::TEMP_PAGES {
                if let Some(oldest) = cache.iter().min_by_key(|(_, p)| p.used).map(|(k, _)| *k) {
                    cache.remove(&oldest);
                }
            }
            cache.insert(key, TempPage::build(&s.doc, r.page).map_err(internal)?);
        }
        let tick = cache.values().map(|p| p.used).max().unwrap_or(0) + 1;
        let page = cache.get_mut(&key).ok_or(CoreError::Internal("render failed".into()))?;
        page.used = tick;
        page.rotation = r.rotation;
        if !page.update(&mut faces, &mut aps, r.source, items) {
            // Geri alınan alanın özgün görünümü: sayfayı baştan kur.
            let mut fresh = TempPage::build(&s.doc, r.page).map_err(internal)?;
            fresh.used = tick;
            fresh.rotation = r.rotation;
            fresh.update(&mut faces, &mut aps, r.source, items);
            cache.insert(key, fresh);
        }
        let page = &cache[&key];
        if page.failed() > 0 {
            self.field_store.draw_failed.borrow_mut().insert(key);
        } else {
            self.field_store.draw_failed.borrow_mut().remove(&key);
        }
        page.display_list(scale, r.rotation).map_err(internal)
    }

    #[allow(clippy::too_many_arguments)]
    fn marked_list(&self, r: PageRef, scale: f32, marks: Option<&[PlacedMark]>, screen: bool, preview: bool, fields: &Shown, overlay: Option<(&PageInfo, OnPage)>, foreign: bool) -> Result<(mupdf::DisplayList, mupdf::Matrix, bool, usize), CoreError> {
        let mut aps = self.field_store.aps.borrow_mut();
        let mut draw = crate::fields_write::FieldDraw { source: r.source, shown: fields, aps: &mut aps, failed: 0 };
        let s = self.sources.get(r.source as usize).ok_or(CoreError::InvalidPages)?;
        let reloaded;
        let originals = if marks.is_none() {
            HashMap::new()
        } else if let Some(file) = self.mark_store.file.get(&(r.source, r.page)) {
            file.iter().filter_map(|placed| match placed.origin {
                Origin::File { obj } => Some((obj, &placed.mark)),
                Origin::New => None,
            }).collect()
        } else {
            // Bir kayıt bekleyen eklemeleri yeni sayfalara taşıyıp dosya önbelleğini sıfırlayabilir.
            let size = s.sizes.get(r.page as usize).ok_or(CoreError::PageOutOfRange)?;
            reloaded = marks_read::read(&s.doc, r.page, *size)?;
            reloaded.marks.iter().map(|(obj, mark)| (*obj, mark)).collect()
        };
        let shown = s.doc.marked_display_list(r, scale, &originals, marks, &self.mark_store, &mut self.fonts.borrow_mut(), screen, preview, &mut draw, overlay, s.page_info_settings.as_deref(), foreign);
        if !fields.items.is_empty() {
            let mut failed = self.field_store.draw_failed.borrow_mut();
            if draw.failed > 0 {
                failed.insert((r.source, r.page));
            } else {
                failed.remove(&(r.source, r.page));
            }
        }
        shown
    }

    pub fn search(&self, needle: &str, from: u32, to: u32, max_hits: usize) -> Result<Vec<SearchHit>, CoreError> {
        let mut out = Vec::new();
        for (page, r) in self.list.iter().enumerate().take(to as usize).skip(from as usize) {
            let left = max_hits - out.len();
            if left == 0 {
                break;
            }
            let s = &self.sources[r.source as usize];
            let size = s.sizes[r.page as usize];
            // Metni çıkarılamayan sayfa atlanır; arama sonraki sayfayla sürer.
            if let Ok(found) = s.doc.search_page(r.page, needle, left) {
                out.extend(found.into_iter().map(|rects| SearchHit {
                    page: page as u32,
                    rects: rects.into_iter().map(|q| rotate_rect(q, size, r.rotation)).collect(),
                }));
            }
        }
        Ok(out)
    }

    pub fn page_text(&self, index: u32) -> Result<Vec<TextLine>, CoreError> {
        let r = self.page_ref(index)?;
        let source = &self.sources[r.source as usize];
        source.doc.page_text(r.page, source.sizes[r.page as usize], r.rotation)
    }

    pub fn edit_lines(&self, index: u32) -> Result<crate::EditLines, CoreError> {
        let r = self.page_ref(index)?;
        let mut cache = self.edit_lines_cache.borrow_mut();
        if let Some((page, lines)) = &*cache {
            if *page == r {
                return Ok(lines.clone());
            }
        }
        let source = &self.sources[r.source as usize];
        let lines = source.doc.edit_lines(r.page, source.sizes[r.page as usize], r.rotation)?;
        *cache = Some((r, lines.clone()));
        Ok(lines)
    }

    pub fn edit_line(&mut self, index: u32, edit: crate::LineEdit) -> Result<ApplyMarkResult, CoreError> {
        self.edit_line_with(index, edit, &Hooks::default())
    }

    pub(crate) fn edit_line_with(&mut self, index: u32, edit: crate::LineEdit, hooks: &Hooks) -> Result<ApplyMarkResult, CoreError> {
        let page = self.page_ref(index)?;
        let key = (page.source, page.page);
        let line = self.edit_lines(index)?.lines.into_iter().find(|line| line.rect == edit.line)
            .ok_or(CoreError::EditRefused(crate::EditRefusal::NoText))?;
        line.status.check()?;
        if edit.unchanged(&line) {
            return Ok(ApplyMarkResult { info: self.info(), marks: self.marks(index)?.marks, dropped_history: false, behind_hidden: false, font_warning: None });
        }
        let (frame, rotation) = self.frame(page)?;
        let view = rotated(frame, rotation);
        let back = (360 - rotation) % 360;
        let anchor = if rotation % 180 == 0 {
            RectPt { x: 0., y: line.baseline, w: 0., h: 0. }
        } else {
            RectPt { x: line.baseline, y: 0., w: 0., h: 0. }
        };
        let baseline = rotate_rect(anchor, view, back).y;
        let mut mark = edit.into_mark(rotate_rect(line.rect, view, back));
        let anchor = crate::edit_line::CorrectionAnchor::Baseline(baseline);
        let add_box = self.prepare_correction_box(page, &mut mark, &line.text, anchor, true)?;
        let font_warning = if add_box { self.fonts.borrow_mut().original_warning(&mark) } else { None };
        let (copy, adjusted) = self.erase_edit_line(index, page, line.rect, hooks)?;
        self.load_marks(key)?;
        self.history.push(self.state());
        let new_source = self.replace_source(page.source, copy);
        self.carry_to_copy(page.source, new_source, &[page.page]);
        let new_key = (new_source, page.page);
        if add_box {
            let mut marks = self.mark_snapshot.as_ref().clone();
            let items = Arc::make_mut(marks.entry(new_key).or_insert_with(|| Arc::new(self.mark_store.file[&new_key].clone())));
            items.push(PlacedMark {
                id: self.mark_store.next_mark(), origin: Origin::New, mark, font_replaced: None,
                correction_font: line.correction_font.map(Arc::new), view_rotation: 0, behind: false,
            });
            self.set_snapshot(Arc::new(marks));
        }
        if let Some(mut adjusted) = adjusted {
            if let Some(record) = Arc::make_mut(&mut self.applied).iter_mut().find(|a| a.page == new_key) {
                adjusted.page.0 = new_source;
                *record = adjusted;
            }
        }
        Arc::make_mut(&mut self.corrected_sources).insert(new_source);
        let dropped_history = self.finish_source_edit();
        Ok(ApplyMarkResult {
            info: self.info(), marks: self.mark_views(PageRef { source: new_source, ..page }), dropped_history, behind_hidden: false, font_warning,
        })
    }

    pub(crate) fn replace_source(&mut self, source: u32, mut copy: Source) -> u32 {
        let new_source = self.sources.len() as u32;
        copy.ocr_origin = copy.ocr_origin.or(self.sources[source as usize].ocr_origin);
        self.sources.push(copy);
        let listed: HashSet<_> = self.list.iter_mut().filter(|r| r.source == source).map(|r| {
            r.source = new_source;
            r.page
        }).collect();
        for &p in &listed {
            let (old, new) = ((source, p), (new_source, p));
            if let Some(&angle) = self.mark_store.rotations.get(&old) {
                self.mark_store.rotations.insert(new, angle);
            }
            if let Some(marks) = self.mark_store.file.get(&old) {
                self.mark_store.file.insert(new, marks.clone());
            }
            if self.mark_store.loaded.contains(&old) {
                self.mark_store.loaded.insert(new);
            }
            if self.mark_store.skipped.contains(&old) {
                self.mark_store.skipped.insert(new);
            }
        }
        self.set_snapshot(Arc::new(self.mark_snapshot.iter().map(|(&(s, p), marks)| {
            let s = if s == source && listed.contains(&p) { new_source } else { s };
            ((s, p), Arc::clone(marks))
        }).collect()));
        let drafts = Arc::make_mut(&mut self.drafts);
        for p in listed {
            if let Some(pending) = drafts.remove(&(source, p)) {
                drafts.insert((new_source, p), pending);
            }
        }
        self.set_field_snapshot(Arc::new(self.field_snapshot.iter().map(|((s, name, class), value)| {
            let s = if *s == source { new_source } else { *s };
            ((s, name.clone(), *class), Arc::clone(value))
        }).collect()));
        if self.applied.iter().any(|a| a.page.0 == source) {
            for record in Arc::make_mut(&mut self.applied).iter_mut().filter(|a| a.page.0 == source) {
                record.page.0 = new_source;
            }
        }
        if self.corrected_sources.contains(&source) {
            let corrected = Arc::make_mut(&mut self.corrected_sources);
            corrected.remove(&source);
            corrected.insert(new_source);
        }
        new_source
    }

    pub(crate) fn finish_source_edit(&mut self) -> bool {
        self.release_unreferenced();
        self.prune_temp();
        let mut dropped_history = false;
        while self.backup_bytes().saturating_add(self.image_bytes(&self.referenced_images())) > self.backup_limit
            && self.history.drop_oldest()
        {
            dropped_history = true;
            self.release_unreferenced();
        }
        dropped_history
    }

    pub fn links(&self, index: u32) -> Result<Vec<PageLink>, CoreError> {
        let r = self.page_ref(index)?;
        let size = self.sources[r.source as usize].sizes[r.page as usize];
        let mut out = Vec::new();
        for l in self.sources[r.source as usize].doc.links(r.page)? {
            let target = match l.target {
                LinkTarget::Page(p) => match self.list.iter().position(|x| x.source == r.source && x.page == p) {
                    Some(i) => LinkTarget::Page(i as u32),
                    None => continue,
                },
                t => t,
            };
            out.push(PageLink { rect: rotate_rect(l.rect, size, r.rotation), target });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod external_tests {
    use super::*;
    #[test]
    fn save_as_back_double_failure_returns_write_error_and_clears_history() {
        let dir = std::env::temp_dir().join(format!("pdf-back-double-failure-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.pdf");
        let b = dir.join("b.pdf");
        std::fs::copy(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/report.pdf"), &a).unwrap();
        let mut ws = Workspace::open(a.clone(), None).unwrap();
        ws.apply(ws.list[..2].to_vec()).unwrap();
        ws.save(SaveTarget::As(b.clone()), BACKUP_LIMIT_BYTES, &Hooks::default(), false, Default::default()).unwrap();
        let before = std::fs::read(&b).unwrap();
        fn break_old_file(path: &Path) { std::fs::write(path, b"broken").unwrap(); }
        let err = ws.save(SaveTarget::As(a), 1, &Hooks { before_restore: Some(break_old_file), fail_rename: true, ..Default::default() }, false, Default::default()).unwrap_err();
        assert_eq!(err, CoreError::Locked);
        assert!(!ws.info().can_undo && !ws.info().can_redo);
        assert_eq!(std::fs::read(&b).unwrap(), before);
        assert_eq!(ws.info().page_count, 2);
        drop(ws);
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn save_as_back_failure_keeps_history() {
        let dir = std::env::temp_dir().join(format!("pdf-back-failure-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.pdf");
        let b = dir.join("b.pdf");
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/report.pdf");
        std::fs::copy(fixture, &a).unwrap();
        let mut ws = Workspace::open(a.clone(), None).unwrap();
        ws.apply(ws.list[..2].to_vec()).unwrap();
        ws.save(SaveTarget::As(b), BACKUP_LIMIT_BYTES, &Hooks::default(), false, Default::default()).unwrap();
        let before = std::fs::read(&a).unwrap();
        for limit in [1, BACKUP_LIMIT_BYTES] {
            let err = ws.save(SaveTarget::As(a.clone()), limit, &Hooks { fail_rename: true, ..Default::default() }, false, Default::default()).unwrap_err();
            assert_eq!(err, CoreError::Locked);
            assert_eq!(std::fs::read(&a).unwrap(), before);
            assert!(ws.info().can_undo);
            assert!(ws.undo().is_some());
            assert_eq!(ws.list.len(), 100);
            assert!(ws.sources[ws.list[1].source as usize].doc.page_size(1).is_ok());
            ws.redo().unwrap();
        }
        drop(ws);
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn status_of_same_changed_missing() {
        let stamp = Some((10, Some(std::time::SystemTime::UNIX_EPOCH)));
        assert_eq!(status_of(stamp, stamp), FileStatus::Same);
        assert_eq!(status_of(Some((11, None)), stamp), FileStatus::Changed);
        assert_eq!(status_of(stamp, None), FileStatus::Changed);
        assert_eq!(status_of(None, stamp), FileStatus::Missing);
        assert_eq!(status_of(None, None), FileStatus::Missing);
    }
}

#[cfg(test)]
mod marks_tests {
    use super::*;
    use crate::{ImageId, Mark, MarkOp, Origin, PointPt, RectPt};
    use mupdf::pdf::{PdfAnnotationType, PdfDocument, PdfObject};

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures").join(name)
    }

    #[test]
    fn split_and_extract_bake_edits() {
        let mut ws = Workspace::open(fixture("small.pdf"), None).unwrap();
        let old = "Bu satir yerinden oynamamali.";
        let new = "Yeni satir";
        let line = ws.edit_lines(0).unwrap().lines.into_iter().find(|line| line.text == old).unwrap();
        ws.edit_line(0, crate::LineEdit {
            line: line.rect, text: new.into(), font: line.nearest, original: line.original,
            size: line.size, bold: line.bold, italic: line.italic, color: line.color,
        }).unwrap();
        let dir = test_dir("split-extract-edits");
        let (extracted, _) = ws.extract(vec![ws.list[0]], &dir, "parca").unwrap();
        let split = ws.split(vec![vec![0]], &dir, "bolum", None);
        assert!(split.failed.is_none());
        assert_eq!(split.written.len(), 1);
        for file in [extracted, split.written[0].clone()] {
            let output = Workspace::open(file.clone(), None).unwrap();
            let lines = output.edit_lines(0).unwrap().lines;
            assert!(lines.iter().any(|line| line.text == new), "{file:?}");
            assert!(lines.iter().all(|line| !line.text.contains(old)), "{file:?}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn page_text_reading_order() {
        let worker = crate::DocWorker::spawn(fixture("small.pdf"), None).unwrap();
        let lines = worker.page_text(0).unwrap();
        let text: Vec<String> = lines.iter().map(|line| line.chars.iter().map(|ch| ch.c).collect()).collect();
        assert_eq!(text, ["Sayin Ahmet Yilmaz, TC 12345678901 numarali basvurunuz alindi.", "Bu satir yerinden oynamamali."]);
        assert!(lines[0].chars[0].quad.ul.x < lines[0].chars[1].quad.ul.x);
        assert_eq!(worker.page_text(u32::MAX).unwrap_err(), CoreError::PageOutOfRange);
    }

    #[test]
    fn page_text_rotated_coords() {
        let mut ws = Workspace::open(fixture("rotated.pdf"), None).unwrap();
        let source = ws.page_text(0).unwrap();
        let a = source[0].chars[0].quad;
        let b = source[0].chars[1].quad;
        assert!((a.ul.x - b.ul.x).abs() < 0.01 && a.ul.y < b.ul.y);
        let height = ws.info().pages[0].height;
        let mut pages = ws.list.clone();
        pages[0].rotation = 90;
        ws.apply(pages).unwrap();
        let rotated = ws.page_text(0).unwrap();
        assert_eq!(rotated[0].chars[0].c, source[0].chars[0].c);
        let q = rotated[0].chars[0].quad;
        for (before, after) in [(a.ul, q.ul), (a.ur, q.ur), (a.ll, q.ll), (a.lr, q.lr)] {
            assert!((after.x - (height - before.y)).abs() < 0.01);
            assert!((after.y - before.x).abs() < 0.01);
        }
    }

    #[test]
    fn page_text_rotated_all_angles() {
        let mut ws = Workspace::open(fixture("rotated.pdf"), None).unwrap();
        let source = ws.page_text(0).unwrap();
        let (w, h) = (ws.info().pages[0].width, ws.info().pages[0].height);
        let quad = |q: crate::QuadPt| [q.ul, q.ur, q.ll, q.lr];
        for (rotation, map) in [
            (180, (|p: PointPt, w: f32, h: f32| PointPt { x: w - p.x, y: h - p.y }) as fn(PointPt, f32, f32) -> PointPt),
            (270, |p, w, _| PointPt { x: p.y, y: w - p.x }),
        ] {
            let mut pages = ws.list.clone();
            pages[0].rotation = rotation;
            ws.apply(pages).unwrap();
            let rotated = ws.page_text(0).unwrap();
            assert_eq!(rotated.len(), source.len());
            for (a, b) in source[0].chars.iter().zip(&rotated[0].chars) {
                assert_eq!(a.c, b.c);
                for (before, after) in quad(a.quad).into_iter().zip(quad(b.quad)) {
                    let want = map(before, w, h);
                    assert!((after.x - want.x).abs() < 0.01 && (after.y - want.y).abs() < 0.01, "{rotation}: {after:?} {want:?}");
                }
            }
        }
    }

    fn cropped_small(dir: &Path, crop: mupdf::Rect) -> PathBuf {
        let path = dir.join("cropped.pdf");
        let doc = PdfDocument::open(fixture("small.pdf").to_str().unwrap()).unwrap();
        doc.load_pdf_page(0).unwrap().set_crop_box(crop).unwrap();
        doc.save(path.to_str().unwrap()).unwrap();
        path
    }

    fn near(a: &crate::QuadPt, b: &crate::QuadPt) -> bool {
        [(a.ul, b.ul), (a.ur, b.ur), (a.ll, b.ll), (a.lr, b.lr)].iter().all(|(p, q)| (p.x - q.x).abs() < 0.01 && (p.y - q.y).abs() < 0.01)
    }

    #[test]
    fn page_text_with_shifted_crop_box() {
        let dir = std::env::temp_dir().join(format!("pdf-text-crop-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let plain = Workspace::open(fixture("small.pdf"), None).unwrap();
        let full = plain.page_text(0).unwrap();
        let ws = Workspace::open(cropped_small(&dir, mupdf::Rect::new(50., 60., 250., 300.)), None).unwrap();
        let cropped = ws.page_text(0).unwrap();
        // `set_crop_box` MuPDF'in y-aşağı uzayını kullanır: ekran uzayı kutunun sol üstünden (50, 60) başlar.
        let (dx, dy) = (50., 60.);
        assert_eq!(cropped.len(), full.len());
        let shift = |p: PointPt| PointPt { x: p.x - dx, y: p.y - dy };
        for (a, b) in full[0].chars.iter().zip(&cropped[0].chars) {
            let want = crate::QuadPt { ul: shift(a.quad.ul), ur: shift(a.quad.ur), ll: shift(a.quad.ll), lr: shift(a.quad.lr) };
            assert!(near(&want, &b.quad), "{:?} {:?}", want, b.quad);
        }
        drop(ws);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn text_quad_survives_highlight_roundtrip() {
        let dir = std::env::temp_dir().join(format!("pdf-text-roundtrip-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cropped = cropped_small(&dir, mupdf::Rect::new(50., 60., 250., 300.));
        for (path, rotations) in [(fixture("rotated.pdf"), [0u16, 90, 180, 270]), (cropped, [0, 90, 180, 270])] {
            let mut ws = Workspace::open(path, None).unwrap();
            for rotation in rotations {
                let mut pages = ws.list.clone();
                pages[0].rotation = rotation;
                ws.apply(pages).unwrap();
                let quad = ws.page_text(0).unwrap()[0].chars[2].quad;
                let mark = Mark::TextMarkup { kind: crate::MarkupKind::Highlight, quads: vec![quad], color: crate::Rgb(255, 255, 0) };
                let added = ws.apply_mark(0, MarkOp::Add(mark)).unwrap();
                let listed = ws.marks(0).unwrap();
                let Mark::TextMarkup { quads, .. } = &listed.marks.last().unwrap().mark else { panic!() };
                assert!(near(&quads[0], &quad), "{rotation}: {:?} {quad:?}", quads[0]);
                let Mark::TextMarkup { quads, .. } = &added.marks.last().unwrap().mark else { panic!() };
                assert!(near(&quads[0], &quad), "{rotation}");
                ws.undo().unwrap();
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn workspace() -> Workspace {
        Workspace::open(fixture("report.pdf"), None).unwrap()
    }

    fn note(x: f32, y: f32) -> Mark {
        Mark::Note { at: PointPt { x, y }, text: "note".into(), created: "D:20261118".into() }
    }

    /// `Add` oluşturma zamanını şimdiye damgalar; karşılaştırma için sabit tarihe çevrilir.
    fn dated(mark: &Mark) -> Mark {
        match mark {
            Mark::Note { at, text, .. } => Mark::Note { at: *at, text: text.clone(), created: "D:20261118".into() },
            other => other.clone(),
        }
    }

    fn mark(ws: &mut Workspace, page: u32) -> crate::ApplyMarkResult {
        ws.apply_mark(page, MarkOp::Add(note(10., 20.))).unwrap()
    }

    #[test]
    fn marks_follow_page_rotation() {
        let mut ws = workspace();
        let page = ws.list[0];
        let width = ws.info().pages[0].width;
        let height = ws.info().pages[0].height;
        for (rotation, expected) in [(90, note(20., height - 30.)), (180, note(width - 30., height - 40.)), (270, note(width - 40., 10.))] {
            ws.apply(vec![PageRef { rotation, ..page }]).unwrap();
            let added = mark(&mut ws, 0);
            assert_eq!(dated(&added.marks[0].mark), note(10., 20.));
            assert_eq!(ws.marks(0).unwrap().marks, added.marks);
            ws.apply(vec![page]).unwrap();
            assert_eq!(dated(&ws.marks(0).unwrap().marks[0].mark), expected);
            ws.undo().unwrap();
            ws.undo().unwrap();
        }
    }

    #[test]
    fn marks_follow_reorder() {
        let mut ws = workspace();
        let added = mark(&mut ws, 0);
        ws.apply(vec![ws.list[1], ws.list[0]]).unwrap();
        assert!(ws.marks(0).unwrap().marks.is_empty());
        assert_eq!(ws.marks(1).unwrap().marks, added.marks);
    }

    #[test]
    fn delete_page_then_undo_restores_marks() {
        let mut ws = workspace();
        let added = mark(&mut ws, 0);
        ws.apply(vec![ws.list[1]]).unwrap();
        assert!(ws.marks(0).unwrap().marks.is_empty());
        ws.undo().unwrap();
        assert_eq!(ws.marks(0).unwrap().marks, added.marks);
    }

    #[test]
    fn duplicate_page_refs_share_marks_by_source() {
        let mut ws = workspace();
        ws.apply(vec![ws.list[0], ws.list[0]]).unwrap();
        let added = mark(&mut ws, 1);
        assert_eq!(ws.marks(0).unwrap().marks, added.marks);
    }

    #[test]
    fn mark_changes_only_that_pages_key() {
        let mut ws = workspace();
        assert!(ws.list.len() >= 2);
        let k0 = ws.info().keys;
        let after_add = mark(&mut ws, 1).info.keys;
        assert_eq!(after_add[0], k0[0]);
        assert_ne!(after_add[1], k0[1]);
        assert!(after_add[1].starts_with(&k0[1]));
        let after_undo = ws.undo().unwrap().keys;
        assert_eq!(after_undo[0], k0[0]);
        assert_ne!(after_undo[1], after_add[1], "undo must change the key again");
        let after_redo = ws.redo().unwrap().keys;
        assert_ne!(after_redo[1], after_add[1], "revisions are never reused");
        assert_eq!(after_redo[0], k0[0]);
    }

    #[test]
    fn undo_redo_marks_and_pages_together() {
        let mut ws = workspace();
        let added = mark(&mut ws, 1);
        ws.apply(vec![ws.list[1]]).unwrap();
        let id = added.marks[0].id;
        ws.apply_mark(0, MarkOp::Delete(id)).unwrap();
        assert!(!ws.info().has_marks);
        ws.undo().unwrap();
        assert_eq!(ws.marks(0).unwrap().marks, added.marks);
        ws.undo().unwrap();
        assert_eq!(ws.marks(1).unwrap().marks, added.marks);
        ws.undo().unwrap();
        assert!(!ws.info().has_marks);
        ws.redo().unwrap();
        ws.redo().unwrap();
        ws.redo().unwrap();
        assert_eq!(ws.list.len(), 1);
        assert!(ws.marks(0).unwrap().marks.is_empty());
    }

    #[test]
    fn history_limit_100_includes_mark_steps() {
        let mut ws = workspace();
        ws.apply(vec![ws.list[0]]).unwrap();
        for _ in 0..100 {
            mark(&mut ws, 0);
        }
        for _ in 0..100 {
            assert!(ws.undo().is_some());
        }
        assert!(ws.undo().is_none());
        assert_eq!(ws.list.len(), 1);
        assert!(ws.marks(0).unwrap().marks.is_empty());
    }

    fn image_mark(image: ImageId) -> Mark {
        Mark::Image { rect: RectPt { x: 0., y: 0., w: 10., h: 10. }, image, upright: 0 }
    }

    #[test]
    fn marks_use_unrotated_source_coordinates() {
        let mut ws = Workspace::open(fixture("rotated.pdf"), None).unwrap();
        let display = ws.info().pages[0];
        let added = mark(&mut ws, 0);
        assert_eq!(dated(&added.marks[0].mark), note(10., 20.));
        let page = ws.list[0];
        assert_eq!(dated(&ws.mark_snapshot[&(page.source, page.page)][0].mark), note(20., display.width - 30.));
    }

    #[test]
    fn mark_updates_and_layer_order_are_undoable() {
        let mut ws = workspace();
        let first = mark(&mut ws, 0).marks[0].id;
        let second = mark(&mut ws, 0).marks[1].id;
        let raised = ws.apply_mark(0, MarkOp::Raise(first)).unwrap();
        assert_eq!(raised.marks.iter().map(|m| m.id).collect::<Vec<_>>(), [second, first]);
        let lowered = ws.apply_mark(0, MarkOp::Lower(first)).unwrap();
        assert_eq!(lowered.marks.iter().map(|m| m.id).collect::<Vec<_>>(), [first, second]);
        let updated = ws.apply_mark(0, MarkOp::Update(first, note(5., 6.))).unwrap();
        assert_eq!(dated(&updated.marks[0].mark), note(5., 6.));
        ws.undo().unwrap();
        assert_eq!(ws.marks(0).unwrap().marks, lowered.marks);
    }

    #[test]
    fn raise_and_lower_stay_within_layer() {
        let mut ws = workspace();
        let (img, _) = ws.add_image(test_png()).unwrap();
        let first = mark(&mut ws, 0).marks[0].id;
        let image = ws.apply_mark(0, MarkOp::Add(image_mark(img))).unwrap().marks[1].id;
        let third = mark(&mut ws, 0).marks[2].id;
        let ids = |r: ApplyMarkResult| r.marks.iter().map(|m| m.id).collect::<Vec<_>>();
        assert_eq!(ids(ws.apply_mark(0, MarkOp::Raise(first)).unwrap()), [third, image, first]);
        assert_eq!(ids(ws.apply_mark(0, MarkOp::Lower(image)).unwrap()), [third, image, first]);
    }

    #[test]
    fn image_png_is_decoded_before_placement() {
        let mut ws = workspace();
        let (id, size) = ws.add_image(test_png()).unwrap();
        assert_eq!(size, SizePt { width: 10., height: 20. });
        assert!(!ws.info().has_marks);
        assert!(!ws.info().can_undo);
        ws.apply_mark(0, MarkOp::Add(image_mark(id))).unwrap();
    }

    fn test_png() -> Vec<u8> {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(10, 20).write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        bytes.into_inner()
    }

    #[test]
    fn image_budget_drops_oldest_steps() {
        let worker = crate::DocWorker::spawn(fixture("report.pdf"), None).unwrap();
        let png = test_png();
        worker.set_backup_limit_for_tests(png.len() as u64);
        let (first, size) = worker.add_image(png.clone()).unwrap();
        assert_eq!(size, SizePt { width: 10., height: 20. });
        let first = worker.apply_mark(0, MarkOp::Add(image_mark(first))).unwrap();
        assert!(!first.dropped_history);
        worker.apply_mark(0, MarkOp::Delete(first.marks[0].id)).unwrap();
        let (second, _) = worker.add_image(png.clone()).unwrap();
        let second = worker.apply_mark(0, MarkOp::Add(image_mark(second))).unwrap();
        assert!(second.dropped_history);
        assert!(worker.info().has_marks);
        assert_eq!(second.marks[0].origin, Origin::New);
        assert!(worker.undo().unwrap().is_some());
        assert!(!worker.info().has_marks);
        assert!(worker.undo().unwrap().is_none());
        assert!(worker.redo().unwrap().is_some());
    }

    #[test]
    fn image_too_large_rejected() {
        let mut ws = workspace();
        assert_eq!(ws.add_image(vec![0; 100 * 1024 * 1024 + 1]), Err(CoreError::ImageTooLarge));
    }

    #[test]
    fn image_invalid_rejected() {
        let mut ws = workspace();
        assert_eq!(ws.add_image(b"not an image".to_vec()), Err(CoreError::ImageInvalid));
        assert_eq!(ws.add_image(b"%PDF-1.7".to_vec()), Err(CoreError::ImageInvalid));
        assert_eq!(ws.add_image(b"\x89PNG\r\n\x1a\n".to_vec()), Err(CoreError::ImageInvalid));
    }

    fn test_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pdf-marks-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn annotated_pdf(path: &Path, include_corrupt: bool) {
        let doc = PdfDocument::open(fixture("small.pdf").to_str().unwrap()).unwrap();
        let mut page = doc.load_pdf_page(0).unwrap();
        let rect = mupdf::Rect::new(20., 30., 40., 50.);
        page.add_text_annotation(rect, "existing note").unwrap();
        page.add_highlight_annotation(mupdf::Quad::from(rect)).unwrap();
        let mut free_text = page.create_annotation(PdfAnnotationType::FreeText).unwrap();
        free_text.set_rect(rect).unwrap();
        free_text.set_contents("text box").unwrap();
        free_text.set_default_appearance("Helv", 12., None).unwrap();
        let mut square = page.create_annotation(PdfAnnotationType::Square).unwrap();
        square.set_rect(rect).unwrap();
        // Bağlantı ve form alanı da ham açıklama dizisinde yer alır.
        let mut annots = page.object().get_dict("Annots").unwrap().unwrap();
        for kind in ["Link", "Widget"] {
            let mut obj = doc.new_dict().unwrap();
            obj.dict_put("Type", PdfObject::new_name("Annot").unwrap()).unwrap();
            obj.dict_put("Subtype", PdfObject::new_name(kind).unwrap()).unwrap();
            obj.dict_put("Rect", square.object().get_dict("Rect").unwrap().unwrap()).unwrap();
            annots.array_push(obj).unwrap();
        }
        if include_corrupt {
            // Desteklenen tür, ama zorunlu geometrisi yok.
            page.create_annotation(PdfAnnotationType::Highlight).unwrap();
        }
        doc.save(path.to_str().unwrap()).unwrap();
    }

    #[test]
    fn file_annots_loaded_once_not_a_history_step() {
        let dir = test_dir("load");
        let path = dir.join("annot.pdf");
        annotated_pdf(&path, false);
        let mut ws = Workspace::open(path, None).unwrap();
        ws.apply(ws.list.clone()).unwrap();
        let loaded = ws.marks(0).unwrap();
        assert_eq!(loaded.marks.len(), 3);
        assert!(!loaded.skipped);
        assert!(loaded.marks.iter().all(|m| matches!(m.origin, Origin::File { obj } if obj > 0)));
        assert!(!ws.info().has_marks);
        ws.undo().unwrap();
        assert_eq!(ws.marks(0).unwrap().marks, loaded.marks);
        assert!(ws.undo().is_none());
        let id = loaded.marks[0].id;
        ws.apply_mark(0, MarkOp::Delete(id)).unwrap();
        assert!(ws.info().has_marks);
        assert_eq!(ws.marks(0).unwrap().marks.len(), 2);
        ws.undo().unwrap();
        assert_eq!(ws.marks(0).unwrap().marks, loaded.marks);
        drop(ws);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn unknown_annots_left_untouched() {
        let dir = test_dir("unknown");
        let path = dir.join("annot.pdf");
        annotated_pdf(&path, false);
        let bytes = std::fs::read(&path).unwrap();
        let mut ws = Workspace::open(path.clone(), None).unwrap();
        let raw_kinds = |ws: &Workspace| {
            let doc = PdfDocument::try_from(ws.sources[0].doc.inner.clone()).unwrap();
            let page = doc.load_pdf_page(0).unwrap();
            let annots = page.object().get_dict("Annots").unwrap().unwrap();
            annots.array_iter().unwrap().map(|obj| {
                obj.unwrap().get_dict("Subtype").unwrap().unwrap().as_name().unwrap()
            }).collect::<Vec<_>>()
        };
        let before = raw_kinds(&ws);
        for kind in [b"Link".as_slice(), b"Widget", b"Square"] {
            assert!(before.iter().any(|name| name == kind));
        }
        let loaded = ws.marks(0).unwrap();
        assert_eq!(loaded.marks.len(), 3);
        assert!(!loaded.skipped);
        assert_eq!(raw_kinds(&ws), before);
        assert_eq!(std::fs::read(path).unwrap(), bytes);
        drop(ws);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn corrupt_annot_skipped_and_flagged() {
        let dir = test_dir("corrupt");
        let path = dir.join("annot.pdf");
        annotated_pdf(&path, true);
        let mut ws = Workspace::open(path, None).unwrap();
        for _ in 0..2 {
            let loaded = ws.marks(0).unwrap();
            assert_eq!(loaded.marks.len(), 3);
            assert!(loaded.skipped);
        }
        drop(ws);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn save_writes_file_annotation_edits_to_copied_pages() {
        let dir = test_dir("save-file");
        let path = dir.join("annot.pdf");
        annotated_pdf(&path, false);
        let mut ws = Workspace::open(path, None).unwrap();
        let page = ws.list[0];
        ws.apply(vec![page, page]).unwrap();
        let loaded = ws.marks(0).unwrap();
        let existing = loaded.marks.iter().find(|mark| matches!(mark.mark, Mark::Note { .. })).unwrap();
        ws.apply_mark(0, MarkOp::Update(existing.id, note(10., 20.))).unwrap();
        let highlight = loaded.marks.iter().find(|mark| matches!(mark.mark, Mark::TextMarkup { .. })).unwrap();
        ws.apply_mark(0, MarkOp::Delete(highlight.id)).unwrap();
        let saved = dir.join("saved.pdf");
        let result = ws.save(SaveTarget::As(saved), BACKUP_LIMIT_BYTES, &Hooks::default(), false, Default::default()).unwrap();
        // Eklemeler dosyaya yazıldı: bekleyen kalmadı, çalışma alanı kaydedilen dosyayı okur.
        assert!(!result.info.has_marks);
        for index in 0..2 {
            let on_disk = ws.marks(index).unwrap();
            assert_eq!(on_disk.marks.len(), 2, "page {index}");
            assert!(on_disk.marks.iter().any(|mark| mark.mark == note(10., 20.)));
            assert!(on_disk.marks.iter().all(|mark| !matches!(mark.mark, Mark::TextMarkup { .. })));
        }
        drop(ws);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn image_budget_reclaims_images_after_page_history_is_dropped() {
        let mut ws = workspace();
        let png = test_png();
        ws.backup_limit = png.len() as u64;
        let (first, _) = ws.add_image(png.clone()).unwrap();
        ws.apply_mark(0, MarkOp::Add(image_mark(first))).unwrap();
        ws.apply(vec![ws.list[1]]).unwrap();
        let (second, _) = ws.add_image(png).unwrap();
        let added = ws.apply_mark(0, MarkOp::Add(image_mark(second))).unwrap();
        assert!(added.dropped_history);
        assert!(!ws.mark_store.images.contains_key(&first));
        assert!(ws.undo().is_some());
        assert_eq!(ws.list.len(), 1);
        assert!(ws.marks(0).unwrap().marks.is_empty());
    }

    #[test]
    fn save_writes_pending_marks_and_clears_dirty() {
        let dir = test_dir("save");
        let path = dir.join("saved.pdf");
        let mut ws = workspace();
        let page = PageRef { rotation: 90, ..ws.list[0] };
        ws.apply(vec![ws.list[1], page, page]).unwrap();
        mark(&mut ws, 1);
        let result = ws.save(SaveTarget::As(path), BACKUP_LIMIT_BYTES, &Hooks::default(), false, Default::default()).unwrap();
        assert!(!result.info.has_marks);
        assert!(ws.marks(0).unwrap().marks.is_empty());
        let at_note = |mark: &MarkView| matches!(&mark.mark, Mark::Note { at, text, .. } if *at == PointPt { x: 10., y: 20. } && text == "note");
        for index in 1..=2 {
            assert!(at_note(&ws.marks(index).unwrap().marks[0]));
        }
        let id = ws.marks(1).unwrap().marks[0].id;
        ws.apply_mark(1, MarkOp::Delete(id)).unwrap();
        assert!(at_note(&ws.marks(2).unwrap().marks[0]));
        let result = ws.save(SaveTarget::Overwrite, 0, &Hooks::default(), false, Default::default()).unwrap();
        assert!(!result.info.has_marks);
        assert!(ws.marks(1).unwrap().marks.is_empty());
        assert!(at_note(&ws.marks(2).unwrap().marks[0]));
        drop(ws);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn write_with_snapshot_over_primary_clears_pending_marks() {
        let dir = test_dir("write-snapshot");
        let path = dir.join("doc.pdf");
        std::fs::copy(fixture("report.pdf"), &path).unwrap();
        let mut ws = Workspace::open(path.clone(), None).unwrap();
        mark(&mut ws, 0);
        assert!(ws.info().has_marks);
        let req = crate::produce::WriteRequest {
            merge: false,
            options: Default::default(),
            pages: ws.list.clone(),
            target: path,
            keep_encryption: true,
            outline: crate::produce::OutlinePolicy::Remap,
            allow_replace: true,
            marks: ws.pending_snapshot(),
            fields: None,
            flatten: false,
            redactions: None,
            clean_metadata: false,
            page_info: None,
        };
        ws.write(req).unwrap();
        assert!(!ws.info().has_marks);
        assert_eq!(ws.marks(0).unwrap().marks.len(), 1);
        drop(ws);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn moving_a_file_free_text_does_not_refit_it() {
        use mupdf::pdf::PdfAnnotationType as Kind;
        let dir = test_dir("tight");
        let path = dir.join("tight.pdf");
        let doc = PdfDocument::open(fixture("small.pdf").to_str().unwrap()).unwrap();
        let mut page = doc.load_pdf_page(0).unwrap();
        let mut free_text = page.create_annotation(Kind::FreeText).unwrap();
        free_text.set_rect(mupdf::Rect::new(20., 30., 60., 40.)).unwrap();
        free_text.set_contents("çok uzun bir metin kutusu içeriği burada yazılı").unwrap();
        free_text.set_default_appearance("Helv", 12., None).unwrap();
        free_text.update().unwrap();
        doc.save(path.to_str().unwrap()).unwrap();
        let mut ws = Workspace::open(path, None).unwrap();
        let loaded = ws.marks(0).unwrap().marks.remove(0);
        let Mark::TextBox { rect, .. } = &loaded.mark else { panic!("not a text box") };
        let mut moved = loaded.mark.clone();
        if let Mark::TextBox { rect: r, .. } = &mut moved {
            r.x += 25.;
        }
        let result = ws.apply_mark(0, MarkOp::Update(loaded.id, moved)).unwrap();
        let Mark::TextBox { rect: after, .. } = &result.marks[0].mark else { panic!("not a text box") };
        assert_eq!((after.w, after.h), (rect.w, rect.h));
        // Metin değişince sığdırma yine çalışır.
        let mut edited = result.marks[0].mark.clone();
        if let Mark::TextBox { text, .. } = &mut edited {
            text.push_str(" daha da uzun bir metin");
        }
        let result = ws.apply_mark(0, MarkOp::Update(loaded.id, edited)).unwrap();
        let Mark::TextBox { rect: grown, .. } = &result.marks[0].mark else { panic!("not a text box") };
        assert!(grown.h > rect.h);
        drop(ws);
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    /// Pillow ile üretilmiş 8x4 JPEG.
    fn test_jpeg() -> Vec<u8> {
        hex("ffd8ffe000104a46494600010100000100010000ffdb004300100b0c0e0c0a100e0d0e1211101318281a181616183123251d283a333d3c3933383740485c4e404457453738506d51575f626768673e4d71797064785c656763ffdb0043011112121815182f1a1a2f634238426363636363636363636363636363636363636363636363636363636363636363636363636363636363636363636363636363ffc00011080004000803012200021101031101ffc4001f0000010501010101010100000000000000000102030405060708090a0bffc400b5100002010303020403050504040000017d01020300041105122131410613516107227114328191a1082342b1c11552d1f02433627282090a161718191a25262728292a3435363738393a434445464748494a535455565758595a636465666768696a737475767778797a838485868788898a92939495969798999aa2a3a4a5a6a7a8a9aab2b3b4b5b6b7b8b9bac2c3c4c5c6c7c8c9cad2d3d4d5d6d7d8d9dae1e2e3e4e5e6e7e8e9eaf1f2f3f4f5f6f7f8f9faffc4001f0100030101010101010101010000000000000102030405060708090a0bffc400b51100020102040403040705040400010277000102031104052131061241510761711322328108144291a1b1c109233352f0156272d10a162434e125f11718191a262728292a35363738393a434445464748494a535455565758595a636465666768696a737475767778797a82838485868788898a92939495969798999aa2a3a4a5a6a7a8a9aab2b3b4b5b6b7b8b9bac2c3c4c5c6c7c8c9cad2d3d4d5d6d7d8d9dae2e3e4e5e6e7e8e9eaf2f3f4f5f6f7f8f9faffda000c03010002110311003f00c7a28a2b84fa83ffd9")
    }

    #[test]
    fn image_jpeg_accepted() {
        let mut ws = workspace();
        let (id, size) = ws.add_image(test_jpeg()).unwrap();
        assert_eq!(size, SizePt { width: 8., height: 4. });
        ws.apply_mark(0, MarkOp::Add(image_mark(id))).unwrap();
    }

    #[test]
    fn watermark_preview_is_capped_and_reused() {
        struct Capture(std::rc::Rc<std::cell::RefCell<Option<mupdf::Pixmap>>>);
        impl mupdf::NativeDevice for Capture {
            fn fill_image(&mut self, image: &mupdf::Image, _: mupdf::Matrix, _: f32, _: mupdf::ColorParams) {
                self.0.replace(Some(image.to_pixmap().unwrap()));
            }
        }

        let mut ws = workspace();
        let mut source = mupdf::Pixmap::new_with_w_h(&mupdf::Colorspace::device_rgb(), 2049, 32, false).unwrap();
        source.clear_with(123).unwrap();
        let mut bytes = Vec::new();
        source.write_jpeg(&mut bytes, 90).unwrap();
        let (image, _) = ws.add_image(bytes).unwrap();
        let page_info = |image| PageInfo {
            watermark: Some(crate::Watermark {
                content: crate::WatermarkContent::Image { image, scale: 0.2, opacity: 1. },
                anchor: crate::Anchor::Grid(4),
                placement: crate::Placement::Front,
                scope: crate::Scope::All,
                keep: crate::Keep::Removable,
            }),
            ..PageInfo::default()
        };
        ws.set_page_info(page_info(image)).unwrap();
        let render = |ws: &Workspace, index: usize, screen, preview| {
            let (list, _, _) = ws.display_list_at(ws.list[index], Some(index), 1., screen, preview).unwrap();
            let captured = std::rc::Rc::new(std::cell::RefCell::new(None));
            let device = mupdf::Device::from_native(Capture(captured.clone())).unwrap();
            list.run(&device, &mupdf::Matrix::IDENTITY, list.bounds()).unwrap();
            drop(device);
            std::rc::Rc::try_unwrap(captured).unwrap().into_inner().unwrap()
        };
        let viewer = render(&ws, 0, true, true);
        let thumbnail = render(&ws, 1, false, true);
        let print = render(&ws, 0, false, false);
        assert!(viewer.width().max(viewer.height()) <= 2048);
        assert_eq!(viewer.samples().as_ptr(), thumbnail.samples().as_ptr());
        assert_eq!(print.width(), 2049);

        let (replacement, _) = ws.add_image(test_jpeg()).unwrap();
        ws.set_page_info(page_info(replacement)).unwrap();
        assert!(ws.mark_store.watermark_preview.get_mut().is_none());
        assert!(ws.mark_store.images.contains_key(&image));
        assert_eq!(render(&ws, 0, true, true).width(), 8);
        ws.set_page_info(PageInfo::default()).unwrap();
        assert!(ws.mark_store.watermark_preview.get_mut().is_none());
    }

    #[test]
    fn page_info_draw_failure_does_not_flag_marks() {
        let mut ws = workspace();
        let (image, _) = ws.add_image(test_jpeg()).unwrap();
        ws.set_page_info(PageInfo {
            watermark: Some(crate::Watermark {
                content: crate::WatermarkContent::Image { image, scale: 1., opacity: 1. },
                anchor: crate::Anchor::Grid(4),
                placement: crate::Placement::Front,
                scope: crate::Scope::All,
                keep: crate::Keep::Removable,
            }),
            ..PageInfo::default()
        }).unwrap();
        ws.mark_store.images.remove(&image);
        let page = ws.list[0];
        assert!(ws.display_list_at(page, Some(0), 1., true, true).is_ok());
        assert!(!ws.marks(0).unwrap().skipped);
        mark(&mut ws, 0);
        assert!(ws.display_list_at(page, Some(0), 1., true, true).is_ok());
        assert!(!ws.marks(0).unwrap().skipped);
    }

    #[test]
    fn image_pixel_cap_rejects_decompression_bomb() {
        let mut ws = workspace();
        let mut png = test_png();
        // IHDR genişlik ve yükseklik alanları: 11000 x 11000 (121 milyon piksel); piksel verisi ayrılmaz.
        png[16..20].copy_from_slice(&11_000u32.to_be_bytes());
        png[20..24].copy_from_slice(&11_000u32.to_be_bytes());
        // IHDR'nin CRC32 değeri yeniden hesaplanır (tür + 13 bayt veri).
        let mut crc = !0u32;
        for byte in &png[12..29] {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = if crc & 1 == 1 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
            }
        }
        png[29..33].copy_from_slice(&(!crc).to_be_bytes());
        assert_eq!(ws.add_image(png), Err(CoreError::ImageTooLarge));
    }

    #[test]
    fn cancelled_unplaced_images_are_released() {
        let mut ws = workspace();
        let (first, _) = ws.add_image(test_png()).unwrap();
        let (second, _) = ws.add_image(test_png()).unwrap();
        assert!(!ws.mark_store.images.contains_key(&first));
        assert_eq!(ws.apply_mark(0, MarkOp::Add(image_mark(first))).unwrap_err(), CoreError::ImageInvalid);
        ws.apply_mark(0, MarkOp::Add(image_mark(second))).unwrap();
        // Yerleştirilen görsel, sonraki seçimde bırakılmaz.
        ws.add_image(test_png()).unwrap();
        assert!(ws.mark_store.images.contains_key(&second));
        assert_eq!(ws.mark_store.images.len(), 2);
    }

    #[test]
    fn invalid_marks_rejected() {
        let p = |x, y| PointPt { x, y };
        let rect = |w, h| RectPt { x: 0., y: 0., w, h };
        let text_box = |rect, size| Mark::TextBox {
            rect, text: "t".into(), font: crate::FontName::Arial, original: None, bake: false, size, bold: false, italic: false, color: crate::Rgb(0, 0, 0), upright: 0,
        };
        let ink = |strokes, width| Mark::Ink { strokes, color: crate::Rgb(0, 0, 0), width, highlighter: false, stamp: false };
        let quad = |x| crate::QuadPt { ul: p(x, 0.), ur: p(1., 0.), ll: p(0., 1.), lr: p(1., 1.) };
        let note = |at, text: String| Mark::Note { at, text, created: String::new() };
        let bad = vec![
            note(p(f32::NAN, 0.), "x".into()),
            note(p(0., f32::INFINITY), "x".into()),
            note(p(14_401., 0.), "x".into()),
            note(p(0., 0.), "x".repeat(10_001)),
            text_box(rect(0., 5.), 12.),
            text_box(rect(5., -1.), 12.),
            text_box(rect(f32::NAN, 5.), 12.),
            text_box(rect(5., 5.), 3.9),
            text_box(rect(5., 5.), 144.1),
            ink(vec![], 1.),
            ink(vec![vec![]], 1.),
            ink(vec![vec![p(0., 0.)]; 1_001], 1.),
            ink(vec![vec![p(0., 0.); 10_001]], 1.),
            ink(vec![vec![p(0., f32::NAN)]], 1.),
            ink(vec![vec![p(0., 0.)]], 0.2),
            ink(vec![vec![p(0., 0.)]], 50.1),
            Mark::TextMarkup { kind: crate::MarkupKind::Highlight, quads: vec![], color: crate::Rgb(0, 0, 0) },
            Mark::TextMarkup { kind: crate::MarkupKind::Highlight, quads: vec![quad(f32::NAN)], color: crate::Rgb(0, 0, 0) },
            Mark::Image { rect: rect(5., 0.), image: ImageId(1), upright: 0 },
        ];
        let mut ws = workspace();
        for (i, mark) in bad.into_iter().enumerate() {
            assert_eq!(ws.apply_mark(0, MarkOp::Add(mark)).unwrap_err(), CoreError::InvalidMark, "case {i}");
        }
        assert!(!ws.info().has_marks);
        // Sınır değerleri geçerlidir.
        for ok in [
            text_box(rect(5., 5.), 4.),
            text_box(rect(5., 5.), 144.),
            ink(vec![vec![p(14_400., -14_400.)]; 1_000], 0.25),
            ink(vec![vec![p(0., 0.); 10_000]], 50.),
            note(p(0., 0.), "x".repeat(10_000)),
        ] {
            ws.apply_mark(0, MarkOp::Add(ok)).unwrap();
        }
    }

    #[test]
    fn update_cannot_change_mark_variant() {
        let mut ws = workspace();
        let id = mark(&mut ws, 0).marks[0].id;
        let text_box = Mark::TextBox {
            rect: RectPt { x: 0., y: 0., w: 5., h: 5. }, text: "t".into(), font: crate::FontName::Arial, original: None, bake: false,
            size: 12., bold: false, italic: false, color: crate::Rgb(0, 0, 0), upright: 0,
        };
        assert_eq!(ws.apply_mark(0, MarkOp::Update(id, text_box)).unwrap_err(), CoreError::InvalidMark);
        assert_eq!(dated(&ws.marks(0).unwrap().marks[0].mark), note(10., 20.));
    }

    #[test]
    fn unknown_mark_id_is_mark_not_found() {
        let mut ws = workspace();
        let unknown = crate::MarkId(999);
        for op in [MarkOp::Update(unknown, note(1., 1.)), MarkOp::Delete(unknown), MarkOp::Raise(unknown), MarkOp::Lower(unknown)] {
            assert_eq!(ws.apply_mark(0, op).unwrap_err(), CoreError::MarkNotFound);
        }
    }

    #[test]
    fn failed_save_remap_demotes_unmapped_file_origins() {
        use mupdf::pdf::PdfAnnotationType as Kind;
        let placed = |obj| PlacedMark { id: crate::MarkId(obj as u64), origin: Origin::File { obj }, mark: note(0., 0.), font_replaced: None, correction_font: None, view_rotation: 0, behind: false };
        let fresh = PlacedMark { id: crate::MarkId(9), origin: Origin::New, mark: note(0., 0.), font_replaced: None, correction_font: None, view_rotation: 0, behind: false };
        let origins = |marks: &[PlacedMark]| marks.iter().map(|m| m.origin).collect::<Vec<_>>();
        let old = [(Kind::Text, 5), (Kind::Highlight, 6)];
        // Başarılı eşleme; listede olmayan nesne düşer.
        let mut marks = vec![placed(5), placed(6), placed(7), fresh.clone()];
        remap_origins(&mut marks, Some(&old), Some(&[(Kind::Text, 15), (Kind::Highlight, 16)]));
        assert_eq!(origins(&marks), [Origin::File { obj: 15 }, Origin::File { obj: 16 }, Origin::New, Origin::New]);
        // Tür, uzunluk uyuşmazlığı ya da okuma hatası: hepsi Origin::New.
        let mismatches: [Option<&Objects>; 3] = [Some(&[(Kind::Text, 15), (Kind::Ink, 16)]), Some(&[(Kind::Text, 15)]), None];
        for new in mismatches {
            let mut marks = vec![placed(5), placed(6)];
            remap_origins(&mut marks, Some(&old), new);
            assert_eq!(origins(&marks), [Origin::New, Origin::New]);
        }
        let mut marks = vec![placed(5)];
        remap_origins(&mut marks, None, Some(&old));
        assert_eq!(origins(&marks), [Origin::New]);
    }

    #[test]
    fn image_pruning_keeps_deleted_file_annots_deleted() {
        let dir = test_dir("prune");
        let path = dir.join("annot.pdf");
        annotated_pdf(&path, false);
        let mut ws = Workspace::open(path, None).unwrap();
        let png = test_png();
        ws.backup_limit = png.len() as u64;
        for placed in ws.marks(0).unwrap().marks {
            ws.apply_mark(0, MarkOp::Delete(placed.id)).unwrap();
        }
        let (first, _) = ws.add_image(png.clone()).unwrap();
        ws.apply_mark(0, MarkOp::Add(image_mark(first))).unwrap();
        ws.apply(vec![ws.list[1]]).unwrap();
        let (second, _) = ws.add_image(png).unwrap();
        let added = ws.apply_mark(0, MarkOp::Add(image_mark(second))).unwrap();
        assert!(added.dropped_history);
        assert!(!ws.mark_store.images.contains_key(&first));
        // Sayfa 0 listede yok ama yeniden eklenirse silinen dosya açıklamaları geri gelmemeli.
        assert!(ws.page_marks((0, 0)).is_empty());
        assert!(ws.mark_snapshot.contains_key(&(0, 0)));
        drop(ws);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rotated_source_with_page_rotation_roundtrips() {
        let mut ws = Workspace::open(fixture("rotated.pdf"), None).unwrap();
        let (width, height) = (ws.info().pages[0].width, ws.info().pages[0].height);
        let page = ws.list[0];
        ws.apply(vec![PageRef { rotation: 90, ..page }]).unwrap();
        let added = mark(&mut ws, 0);
        assert_eq!(dated(&added.marks[0].mark), note(10., 20.));
        // Toplam 180 derece: kayıtlı çerçeve (kaynağın /Rotate uygulanmamış hali) 595x842.
        assert_eq!(dated(&ws.mark_snapshot[&(page.source, page.page)][0].mark), note(height - 30., width - 40.));
        ws.apply(vec![page]).unwrap();
        assert_eq!(dated(&ws.marks(0).unwrap().marks[0].mark), note(20., height - 30.));
    }

    fn annotated_variant(path: &Path, base: &str, crop: Option<mupdf::Rect>) {
        let doc = PdfDocument::open(fixture(base).to_str().unwrap()).unwrap();
        let mut page = doc.load_pdf_page(0).unwrap();
        if let Some(crop) = crop {
            page.set_crop_box(crop).unwrap();
        }
        page.add_text_annotation(mupdf::Rect::new(20., 30., 60., 50.), "note").unwrap();
        page.add_highlight_annotation(mupdf::Quad::from(mupdf::Rect::new(20., 30., 60., 50.))).unwrap();
        doc.save(path.to_str().unwrap()).unwrap();
    }

    #[test]
    fn file_note_anchor_on_rotated_source() {
        let dir = test_dir("rotsrc");
        let path = dir.join("annot.pdf");
        annotated_variant(&path, "rotated.pdf", None);
        let mut ws = Workspace::open(path, None).unwrap();
        let width = ws.info().pages[0].width;
        let loaded = ws.marks(0).unwrap();
        let stored = &ws.mark_store.file[&(0, 0)];
        // NoRotate simge sayfayla dönmez: MuPDF Rect'in sol üst köşesine sabitler, gösterilen sol üst köşe (60,30). 20x20 simge geri döndürülür; sol üst köşesi (y, W - (x + 20)).
        let at = stored.iter().find_map(|m| match &m.mark {
            Mark::Note { at, .. } => Some(*at),
            _ => None,
        });
        assert_eq!(at, Some(PointPt { x: 30., y: width - 80. }));
        // Kaynak sayfa görünümünde diğer açıklamalar ekrandaki yerine geri döner.
        let Mark::TextMarkup { quads, .. } = &loaded.marks.iter().find(|m| matches!(m.mark, Mark::TextMarkup { .. })).unwrap().mark else { panic!() };
        assert_eq!((quads[0].ul.x, quads[0].ul.y), (20., 30.));
        drop(ws);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn file_annots_on_page_with_cropbox_origin() {
        let dir = test_dir("crop");
        let path = dir.join("annot.pdf");
        annotated_variant(&path, "small.pdf", Some(mupdf::Rect::new(50., 60., 250., 300.)));
        let mut ws = Workspace::open(path, None).unwrap();
        assert_eq!((ws.info().pages[0].width, ws.info().pages[0].height), (200., 240.));
        let loaded = ws.marks(0).unwrap();
        assert_eq!(loaded.marks.len(), 2);
        let Mark::Note { at, .. } = &loaded.marks.iter().find(|m| matches!(m.mark, Mark::Note { .. })).unwrap().mark else { panic!() };
        assert_eq!(*at, PointPt { x: 20., y: 30. });
        drop(ws);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
