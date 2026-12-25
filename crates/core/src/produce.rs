//! PDF üretici: sayfa listesini geçici dosyaya yazar, yeniden açıp doğrular, sonra hedefin yerine atomik koyar.
//! Hedef, doğrulanmış yeni dosya hazır olmadan asla değişmez; geçici dosya her hata yolunda silinir.
use crate::document::{Document, SizePt};
use crate::edit::PageRef;
use crate::error::CoreError;
use crate::marks::{Mark, Origin};
use crate::marks_write::{supported_annots, write_page_marks, Expected};
use crate::{page_info_read, page_info_write};
use crate::render::marks_draw::{DrawState, FontCache};
use crate::save_options::{CompressLevel, EncryptionPolicy, OutputSecurity, SaveOptions};
use crate::workspace::{has_signed_signature, open_source, rotated, Secret, Source, Workspace};
use mupdf::document::Location;
use mupdf::link::LinkDestination;
use mupdf::pdf::document::{Encryption, PdfWriteOptions};
use mupdf::pdf::{PdfDocument, PdfObject};
use mupdf::{DestinationKind, InsertPdfOptions, MetadataName, Outline, PageSelection, TextPageFlags};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::SystemTime;

/// Birleştir girişi: `source` dosyasının tüm sayfaları, çıktıda `start` konumundan (0 tabanlı) başlayarak sırayla.
pub struct MergeEntry {
    pub name: String,
    pub source: u32,
    pub start: u32,
}

pub enum OutlinePolicy {
    /// Kaynak 0'ın yer imleri yeni sıraya göre düzeltilir; silinen sayfaya gidenler düşer.
    Remap,
    /// Birleştir: her giriş (kart) için bir üst yer imi, giriş sırasıyla; kendi kaynağının yer imleri altında toplanır.
    PerEntry(Vec<MergeEntry>),
}

pub struct WriteRequest {
    pub merge: bool,
    pub pages: Vec<PageRef>,
    pub target: PathBuf,
    pub keep_encryption: bool,
    pub outline: OutlinePolicy,
    pub allow_replace: bool,
    /// Yazılacak eklemelerin anlık görüntüsü (sayfa başına tam küme); `None`: açıklamalara dokunulmaz.
    pub marks: Option<std::sync::Arc<crate::marks::MarkSnapshot>>,
    /// Yazılacak form alanı değerleri (değişenler); `None`: alanlara dokunulmaz.
    pub fields: Option<std::sync::Arc<crate::fields::FieldSnapshot>>,
    /// Alanları sayfaya basıp `/AcroForm`'u kaldırır (sabitleyerek kaydet).
    pub flatten: bool,
    /// Dışa aktarmada ek Sil kayıtları. Yazıcı, çıktıdaki sayfaların zorunlu kayıtlarını çalışma alanından alır.
    pub redactions: Option<std::sync::Arc<Vec<crate::drafts::Applied>>>,
    /// Trailer `/Info` ve bütün XMP üst verisi kaldırılır.
    pub clean_metadata: bool,
    pub options: SaveOptions,
    pub page_info: Option<Box<page_info_write::PageInfoOutput>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteWarning {
    /// Silinen sayfalar yüzünden etiket (yapı) ağacı çıktıdan çıkarıldı.
    TagsRemoved,
    /// Başka kaynaktan alınan sayfalardaki form alanları aktarılmadı.
    FormFieldsDropped,
    /// Şifreli kaynaktan gelen sayfalar şifresiz yeni dosyaya yazıldı.
    EncryptionRemoved,
    /// Bir kutu yedek yazı tipine düştü ya da iki yazı tipinde de olmayan harf içeriyor.
    FontFallback,
    CompressionNoGain,
    CompressionFailed,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WriteReport {
    pub warnings: Vec<WriteWarning>,
}

/// Yalnızca testler sıfırdan farklı değer kurar; üretimde hep varsayılan.
#[derive(Default)]
pub(crate) struct Hooks {
    #[cfg(test)]
    pub after_trial_save: Option<fn(Option<CompressLevel>, &Path) -> Result<(), CoreError>>,
    #[cfg(test)]
    pub fail_after_temp: bool,
    #[cfg(test)]
    pub force_verify_fail: bool,
    /// Yer değiştirme adımı `Locked` ile başarısız olur.
    pub fail_rename: bool,
    /// Diske yazma (`sync_all`) adımı başarısız olur (kaynak bırakılmadan önce).
    #[cfg(test)]
    pub fail_sync: bool,
    /// Kaynak 0'ı yeniden açma her denemede başarısız olur.
    #[cfg(test)]
    pub fail_reopen: bool,
    /// Taban denetimi için yazılan geçici dosyadan hemen sonra çağrılır (içerik açık metin mi sınamak için).
    #[cfg(test)]
    pub scratch_written: Option<fn(&Path)>,
    /// Yer değiştirmeden hemen önce çağrılır (hedefin bu sırada oluşmasını simüle eder).
    #[cfg(test)]
    pub before_swap: Option<fn(&Path)>,
    /// Kaynak yeniden açılmadan hemen önce çağrılır (kurtarma yolunda eski dosyanın bozulmasını simüle eder).
    #[cfg(test)]
    pub before_restore: Option<fn(&Path)>,
    /// İlk eklemeli sayfadan son desteklenen açıklamayı düşürür (kayıt sonrası denetimi sınamak için).
    #[cfg(test)]
    pub drop_annot: bool,
    /// İlk görsel eklemesinin XObject girdisini yazımdan sonra siler (kayıt sonrası görsel denetimini sınamak için).
    #[cfg(test)]
    pub drop_image_xobject: bool,
    #[cfg(test)]
    pub force_original_embed_fail: bool,
    #[cfg(test)]
    pub before_marked_bake: Option<fn(&PdfObject)>,
    /// İlk değişen alanın `/V` değerini yazımdan sonra bozar (kayıt sonrası form denetimini sınamak için).
    #[cfg(test)]
    pub corrupt_field: bool,
    /// Sil, bu liste sırasındaki sayfada (0 tabanlı) hata verir (hepsi-ya-hiç denetimi için).
    #[cfg(test)]
    pub fail_redact_page: Option<u32>,
    #[cfg(test)]
    pub after_redact: Option<fn(&mut PdfDocument, i32)>,
    #[cfg(test)]
    pub after_line_erase: Option<fn(&mut PdfDocument, i32)>,
    #[cfg(test)]
    pub before_redact_verify: Option<fn(&Path)>,
    /// Yazımdan sonra, silinen ilk dizgi `/Info /Subject`'e yazılır (silme doğrulamasının yakaladığını sınamak için).
    #[cfg(test)]
    pub leak_redacted: bool,
    /// Her sayfanın `/MediaBox` ve `/CropBox`'ı 5 pt sağa kaydırılır (boyut aynı, harfler kayar): silme doğrulamasının harf yeri denetimini sınamak için.
    #[cfg(test)]
    pub shift_crop: bool,
}

/// Dosya damgası: boyut + değişiklik zamanı.
pub(crate) type Stamp = (u64, Option<SystemTime>);

pub(crate) fn stamp_of(p: &Path) -> Option<Stamp> {
    let m = std::fs::metadata(p).ok()?;
    Some((m.len(), m.modified().ok()))
}

/// İki açıyı toplar; taşmayı önlemek için her biri önce 360'a indirilir (0..360).
pub(crate) fn add_rotation(a: i32, b: i32) -> i32 {
    (a.rem_euclid(360) + b.rem_euclid(360)) % 360
}

fn internal(what: &str) -> CoreError {
    CoreError::Internal(what.into())
}

fn pdf_err(_: mupdf::Error) -> CoreError {
    internal("pdf operation failed")
}

/// Windows hata kodları (`raw_os_error`); yol ya da dosya adı hata metnine girmez.
pub fn io_err(e: &std::io::Error) -> CoreError {
    match e.raw_os_error() {
        Some(32 | 33) => CoreError::Locked,
        Some(112 | 39) => CoreError::DiskFull,
        Some(5) => CoreError::ReadOnly,
        _ if e.kind() == std::io::ErrorKind::NotFound => CoreError::NotFound,
        _ => internal("file system error"),
    }
}

/// Yeniden adlandırmada erişim reddi, hedef salt okunur değilse hedefin başka bir işlemde açık olmasıdır.
pub(crate) fn rename_err(e: &std::io::Error, target: &Path) -> CoreError {
    let readonly = std::fs::metadata(target).map(|m| m.permissions().readonly()).unwrap_or(false);
    match e.raw_os_error() {
        Some(5) if !readonly => CoreError::Locked,
        _ => io_err(e),
    }
}

/// Aynı dosya mı (kısa ad, bağlantı noktası ve büyük/küçük harf farkları çözülür); var olmayan yol için false.
pub fn same_file(a: &Path, b: &Path) -> bool {
    matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(x), Ok(y)) if x == y)
}

/// Düşünce dosyayı siler (`disarm` ile vazgeçilir).
pub(crate) struct TempFile {
    pub(crate) path: PathBuf,
    pub(crate) armed: bool,
}

impl TempFile {
    pub(crate) fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        if self.armed {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

static COUNTER: AtomicU32 = AtomicU32::new(0);

/// `.<ad>.<rastgele>.tmp`, hedefle aynı klasörde. Rastgele kısım: zaman + işlem no + sayaç.
fn create_temp(target: &Path) -> Result<TempFile, CoreError> {
    create_temp_file(target).map(|(tmp, _)| tmp)
}

pub(crate) fn create_temp_file(target: &Path) -> Result<(TempFile, std::fs::File), CoreError> {
    let dir = target.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let stem = target.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    for _ in 0..32 {
        let nanos = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!(".{stem}.{:x}{:x}{n:x}.tmp", nanos, std::process::id()));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((TempFile { path, armed: true }, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(io_err(&e)),
        }
    }
    Err(internal("could not create temp file"))
}

fn validate(ws: &Workspace, req: &WriteRequest) -> Result<(), CoreError> {
    let ok = !req.pages.is_empty()
        && req.pages.iter().all(|r| {
            matches!(r.rotation, 0 | 90 | 180 | 270)
                && ws.sources.get(r.source as usize).is_some_and(|s| (r.page as usize) < s.sizes.len())
        });
    let names_ok = match &req.outline {
        OutlinePolicy::Remap => true,
        OutlinePolicy::PerEntry(entries) => entries.iter().all(|e| ws.sources.get(e.source as usize).is_some_and(|s| e.start as usize + s.sizes.len() <= req.pages.len())),
    };
    if ok && names_ok {
        Ok(())
    } else {
        Err(CoreError::InvalidPages)
    }
}

/// Kaynağın yeni açılmış kopyası (saklanan parolayla) ve şifreli olup olmadığı.
pub(crate) fn open_fresh(s: &Source) -> Result<(PdfDocument, bool), CoreError> {
    let mut d = match &s.bytes {
        Some(b) => PdfDocument::from_shared_bytes(b.clone()).map_err(|_| CoreError::Corrupt)?,
        None => {
            let utf8 = s.path.to_str().ok_or_else(|| internal("path is not valid UTF-8"))?;
            PdfDocument::open(utf8).map_err(|_| CoreError::Corrupt)?
        }
    };
    if d.needs_password().map_err(pdf_err)? {
        let pw = s.password.as_ref().ok_or(CoreError::NeedsPassword)?;
        if !d.authenticate(pw.as_str()).map_err(pdf_err)? {
            return Err(CoreError::WrongPassword);
        }
    }
    let encrypted = d.metadata(MetadataName::Encryption).map_err(pdf_err)? != "None";
    Ok((d, encrypted))
}

/// Hedef (dizi, `/D` içeren sözlük ya da bunlara dolaylı başvuru) `dead` sayfalardan birine mi gidiyor.
fn targets_dead(obj: &PdfObject, dead: &HashSet<i32>, depth: u8) -> Result<bool, mupdf::Error> {
    if obj.is_array()? {
        if let Some(first) = obj.get_array(0)? {
            if first.is_indirect()? {
                return Ok(dead.contains(&first.as_indirect()?));
            }
        }
    } else if obj.is_dict()? && depth < 4 {
        if let Some(d) = obj.get_dict("D")? {
            return targets_dead(&d, dead, depth + 1);
        }
    }
    Ok(false)
}

fn link_is_dead(a: &PdfObject, dead: &HashSet<i32>) -> Result<bool, mupdf::Error> {
    if let Some(d) = a.get_dict("Dest")? {
        return targets_dead(&d, dead, 0);
    }
    match a.get_dict("A")? {
        Some(act) => targets_dead(&act, dead, 0),
        None => Ok(false),
    }
}

/// Kalan sayfadaki ek açıklamalardan: silinen sayfaya giden bağlantılar silinir; silinen bir ek açıklamaya
/// `/IRT` ya da `/Popup` ile bağlananların o anahtarı düşer. Yoksa silinen sayfa dosyada kalır.
fn strip_dead_refs(page: &PdfObject, dead: &HashSet<i32>, dead_annots: &HashSet<i32>) -> Result<(), mupdf::Error> {
    let Some(mut annots) = page.get_dict("Annots")? else { return Ok(()) };
    let mut i = annots.len()? as i32;
    while i > 0 {
        i -= 1;
        let Some(mut a) = annots.get_array(i)? else { continue };
        if !a.is_dict()? {
            continue;
        }
        let is_link = a.get_dict("Subtype")?.is_some_and(|s| s.as_name().is_ok_and(|n| n == b"Link"));
        if is_link && link_is_dead(&a, dead)? {
            annots.array_delete(i)?;
            continue;
        }
        for key in ["IRT", "Popup"] {
            if let Some(t) = a.get_dict(key)? {
                if indirect_in(&t, dead_annots)? {
                    a.dict_delete(key)?;
                }
            }
        }
    }
    Ok(())
}

fn indirect_in(obj: &PdfObject, set: &HashSet<i32>) -> Result<bool, mupdf::Error> {
    Ok(obj.is_indirect()? && set.contains(&obj.as_indirect()?))
}

fn field_dead(f: &PdfObject, dead: &HashSet<i32>, dead_annots: &HashSet<i32>) -> Result<bool, mupdf::Error> {
    if indirect_in(f, dead_annots)? {
        return Ok(true);
    }
    if let Some(p) = f.get_dict("P")? {
        if indirect_in(&p, dead)? {
            return Ok(true);
        }
    }
    if let Some(mut kids) = f.get_dict("Kids")? {
        let before = kids.len()?;
        prune_fields(&mut kids, dead, dead_annots)?;
        return Ok(before > 0 && kids.len()? == 0);
    }
    Ok(false)
}

fn prune_fields(fields: &mut PdfObject, dead: &HashSet<i32>, dead_annots: &HashSet<i32>) -> Result<(), mupdf::Error> {
    let mut i = fields.len()? as i32;
    while i > 0 {
        i -= 1;
        if let Some(f) = fields.get_array(i)? {
            if field_dead(&f, dead, dead_annots)? {
                fields.array_delete(i)?;
            }
        }
    }
    Ok(())
}

fn prune_name_tree(node: &PdfObject, dead: &HashSet<i32>, depth: u8) -> Result<(), mupdf::Error> {
    if let Some(mut names) = node.get_dict("Names")? {
        let mut i = names.len()? as i32 - 2;
        while i >= 0 {
            if let Some(v) = names.get_array(i + 1)? {
                if targets_dead(&v, dead, 0)? {
                    names.array_delete(i + 1)?;
                    names.array_delete(i)?;
                }
            }
            i -= 2;
        }
    }
    if let (Some(kids), true) = (node.get_dict("Kids")?, depth < 16) {
        for j in 0..kids.len()? {
            if let Some(k) = kids.get_array(j as i32)? {
                prune_name_tree(&k, dead, depth + 1)?;
            }
        }
    }
    Ok(())
}

/// Silinen sayfaları tutan her şeyi katalogdan temizler (sayfa ağacından çıkarmak nesneyi dosyadan atmaz).
/// Dönüş: etiket ağacı çıkarıldı mı.
fn scrub_catalog(base: &PdfDocument, dead: &HashSet<i32>, dead_annots: &HashSet<i32>) -> Result<bool, mupdf::Error> {
    let mut cat = base.catalog()?;
    if let Some(form) = cat.get_dict("AcroForm")? {
        if let Some(mut fields) = form.get_dict("Fields")? {
            prune_fields(&mut fields, dead, dead_annots)?;
        }
    }
    if let Some(mut d) = cat.get_dict("Dests")? {
        let mut i = d.dict_len()? as i32;
        while i > 0 {
            i -= 1;
            if let (Some(k), Some(v)) = (d.get_dict_key(i)?, d.get_dict_val(i)?) {
                if targets_dead(&v, dead, 0)? {
                    d.dict_delete(k)?;
                }
            }
        }
    }
    if let Some(tree) = cat.get_dict("Names")?.map(|n| n.get_dict("Dests")).transpose()?.flatten() {
        prune_name_tree(&tree, dead, 0)?;
    }
    if let Some(oa) = cat.get_dict("OpenAction")? {
        if targets_dead(&oa, dead, 0)? {
            cat.dict_delete("OpenAction")?;
        }
    }
    let tagged = cat.get_dict("StructTreeRoot")?.is_some();
    if tagged {
        // Etiket ağacı (/Pg, /ParentTree) silinen sayfalara başvurur; budamak yerine tümü çıkarılır.
        cat.dict_delete("StructTreeRoot")?;
        cat.dict_delete("MarkInfo")?;
    }
    Ok(tagged)
}

/// Aktarılan sayfaya kaynak sayfanın ek açıklamalarını kopyalar (graft yalnız içerik anahtarlarını taşır).
/// Form alanları, iç bağlantılar ve açılır pencereler atlanır; başka sayfalara başvuran anahtarlar düşer.
/// Dönüş: kaynak sayfada form alanı vardı mı ve kaynak açıklama nesne numarası → yeni nesne eşlemesi (doğrudan açıklamalar yeni
/// nesneye dönüşür ama eşlemede yoktur: kaynakta numaraları olmadığından dosyadan okunmazlar).
fn copy_annots(base: &mut PdfDocument, src: &PdfDocument, src_page: usize, new_index: usize) -> Result<(bool, HashMap<i32, PdfObject>), mupdf::Error> {
    let sp = src.find_page(src_page as i32)?;
    let mut mapping = HashMap::new();
    let Some(annots) = sp.get_dict("Annots")? else { return Ok((false, mapping)) };
    let mut map = base.new_graft_map()?;
    let mut page = base.find_page(new_index as i32)?;
    let mut list: Option<PdfObject> = None;
    let mut widgets = false;
    for i in 0..annots.len()? {
        let Some(a) = annots.get_array(i as i32)? else { continue };
        if !a.is_dict()? {
            continue;
        }
        let sub = a.get_dict("Subtype")?.map(|s| s.as_name()).transpose()?.unwrap_or_default();
        match sub.as_slice() {
            b"Widget" => {
                widgets = true;
                continue;
            }
            b"Popup" => continue,
            b"Link" => {
                let goto = a
                    .get_dict("A")?
                    .and_then(|x| x.get_dict("S").ok().flatten())
                    .is_some_and(|s| s.as_name().is_ok_and(|n| n == b"GoTo"));
                if a.get_dict("Dest")?.is_some() || goto {
                    continue;
                }
            }
            _ => {}
        }
        let mut copy = a.copy_dict()?;
        // Bunlar kaynak sayfa ağacına ya da atlanan ek açıklamalara başvurur; graft bütün belgeyi sürüklerdi.
        for key in ["P", "Parent", "Popup", "IRT", "StructParent"] {
            copy.dict_delete(key)?;
        }
        let grafted = map.graft_object(&copy)?;
        let mut item = base.add_object(&grafted)?;
        item.dict_put("P", page.clone())?;
        if a.is_indirect()? {
            mapping.insert(a.as_indirect()?, item.clone());
        }
        if list.is_none() {
            list = Some(base.new_array()?);
        }
        if let Some(l) = list.as_mut() {
            l.array_push(item)?;
        }
    }
    if let Some(l) = list {
        page.dict_put("Annots", l)?;
    }
    Ok((widgets, mapping))
}

/// Yer imi ağacını eşlemeye göre yeniden kurar. Hedefi gidenin başlığı, hayatta kalan çocuğu varsa hedefsiz kalır.
fn remap(items: Vec<Outline>, f: &dyn Fn(u32) -> Option<u32>) -> Vec<Outline> {
    items
        .into_iter()
        .filter_map(|o| {
            let down = remap(o.down, f);
            let dest = o.dest.and_then(|mut d| {
                let n = f(d.loc.page_number)?;
                d.loc.page_number = n;
                d.loc.page_in_chapter = n;
                Some(d)
            });
            if dest.is_none() && o.uri.is_none() && down.is_empty() {
                return None;
            }
            Some(Outline { title: o.title, uri: o.uri, dest, down })
        })
        .collect()
}

struct Built {
    /// Çıktıdaki her sayfanın beklenen `/Rotate` değeri.
    rotations: Vec<i32>,
    warnings: Vec<WriteWarning>,
    /// Özgün (taban) dosyada sayfa ağacının dışında kalan `/Type /Page` nesneleri.
    baseline_orphans: Option<usize>,
    /// Çıktıdaki her sayfa için yazılan eklemelerin beklenen sayıları (eklemesiz sayfa: `None`).
    marks: Vec<Option<Expected>>,
    retained_annots: Vec<Option<RetainedAnnots>>,
    /// Yazılan form değerleri ve değerli sayfalar (denetim için).
    fields: crate::fields_write::Written,
    page_info: page_info_write::Written,
    cleaned_text: HashMap<usize, (String, String)>,
}

#[derive(PartialEq, Eq)]
pub(crate) struct AnnotState {
    values: Vec<Option<String>>,
    value: Option<String>,
    uri: Option<String>,
}

struct RetainedAnnots {
    items: Vec<AnnotState>,
    links: Vec<crate::text::PageLink>,
}

pub(crate) fn annot_state(annot: &PdfObject) -> Result<AnnotState, mupdf::Error> {
    let direct = |o: Option<PdfObject>| -> Result<Option<String>, mupdf::Error> {
        Ok(o.map(|o| o.resolve()).transpose()?.flatten().map(|o| o.to_string()))
    };
    let values = ["Subtype", "Rect", "Contents", "AS", "NM"].into_iter()
        .map(|key| direct(annot.get_dict(key)?))
        .collect::<Result<_, _>>()?;
    let value = if subtype_is(annot, &[b"Widget"])? { direct(annot.get_dict_inheritable("V")?)? } else { None };
    let uri = match annot.get_dict("A")? {
        Some(action) => direct(action.get_dict("URI")?)?,
        None => None,
    };
    Ok(AnnotState { values, value, uri })
}

pub(crate) fn annots(page: &PdfObject) -> Result<Vec<PdfObject>, mupdf::Error> {
    match page.get_dict("Annots")? {
        Some(array) if array.is_array()? => array.array_iter()?.collect(),
        _ => Ok(Vec::new()),
    }
}

fn bake_edit_boxes(base: &mut PdfDocument, marked: &[Vec<i32>], _hooks: &Hooks) -> Result<Vec<Option<RetainedAnnots>>, CoreError> {
    let fail = |_: mupdf::Error| CoreError::MarksVerifyFailed;
    let mut stash = Vec::new();
    let mut expected: Vec<Option<RetainedAnnots>> = (0..marked.len()).map(|_| None).collect();
    let doc = Document { inner: mupdf::Document::clone(base), pages: marked.len() as u32 };
    for (i, selected) in marked.iter().enumerate() {
        let mut page = base.find_page(i as i32).map_err(fail)?;
        let Some(original) = page.get_dict("Annots").map_err(fail)? else { continue };
        if selected.is_empty() {
            page.dict_delete("Annots").map_err(fail)?;
            stash.push((page, original));
            continue;
        }
        let mut only = base.new_array().map_err(fail)?;
        let mut kept = base.new_array().map_err(fail)?;
        let mut states = Vec::new();
        let xobjects = match page.get_dict_inheritable("Resources").map_err(fail)? {
            Some(resources) => resources.get_dict("XObject").map_err(fail)?,
            None => None,
        };
        for mut item in annots(&page).map_err(fail)? {
            if item.as_indirect().is_ok_and(|x| selected.contains(&x)) {
                #[cfg(test)]
                if let Some(hook) = _hooks.before_marked_bake {
                    hook(&item);
                }
                if let Some(xobjects) = &xobjects {
                    // Eski görünümün adını korumak için kutuya yeni bir nesne numarası ver.
                    while xobjects.get_dict(format!("Annot{}", item.as_indirect().map_err(fail)?).as_str()).map_err(fail)?.is_some() {
                        item = base.add_object(&item.copy_dict().map_err(fail)?).map_err(fail)?;
                    }
                }
                only.array_push(item).map_err(fail)?;
            } else {
                states.push(annot_state(&item).map_err(fail)?);
                kept.array_push(item).map_err(fail)?;
            }
        }
        if only.len().map_err(fail)? != selected.len() {
            return Err(CoreError::MarksVerifyFailed);
        }
        let links = doc.links(i as u32).map_err(|_| CoreError::MarksVerifyFailed)?;
        page.dict_put("Annots", only).map_err(fail)?;
        stash.push((page, kept));
        expected[i] = Some(RetainedAnnots { items: states, links });
    }
    bake_marked(base, marked.len()).map_err(fail)?;
    for (mut page, kept) in stash {
        if kept.is_array().map_err(fail)? && kept.len().map_err(fail)? == 0 {
            page.dict_delete("Annots").map_err(fail)?;
        } else {
            page.dict_put("Annots", kept).map_err(fail)?;
        }
    }
    Ok(expected)
}

/// Yalnız yazıcının seçtiği kutular geçici açıklama dizilerinde bulunur.
fn bake_marked(base: &mut PdfDocument, pages: usize) -> Result<(), mupdf::Error> {
    unshare_pages(base, pages)?;
    for i in 0..pages {
        let mut page = base.find_page(i as i32)?;
        if page.get_dict("Annots")?.is_none() {
            continue;
        }
        let mut own = match page.get_dict_inheritable("Resources")? {
            Some(resources) => resources.copy_dict()?,
            None => base.new_dict()?,
        };
        if let Some(xobjects) = own.get_dict("XObject")? {
            own.dict_put("XObject", xobjects.copy_dict()?)?;
        }
        page.dict_put("Resources", own)?;
    }
    base.bake(true, false)
}

/// Sayfaların ortak kullandığı `/Contents` ve `/Resources` (dolaylı nesne; `/Resources` üst düğümden kalıtılmış olabilir) her sayfaya kendi
/// sığ kopyası olarak verilir: sabitleme basılan çizimi `/Contents` dizisine ve `/XObject` kaynaklarına ekler, ortak olsaydı bu çizim
/// başka sayfalarda da görünürdü.
fn unshare_pages(base: &mut PdfDocument, pages: usize) -> Result<(), mupdf::Error> {
    let resources = |page: &PdfObject| page.get_dict_inheritable("Resources");
    let (mut contents, mut res): (HashMap<i32, usize>, HashMap<i32, usize>) = (HashMap::new(), HashMap::new());
    for i in 0..pages {
        let page = base.find_page(i as i32)?;
        if let Some(c) = page.get_dict("Contents")?.filter(|c| c.is_indirect().unwrap_or(false)) {
            *contents.entry(c.as_indirect()?).or_default() += 1;
        }
        if let Some(r) = resources(&page)?.filter(|r| r.is_indirect().unwrap_or(false)) {
            *res.entry(r.as_indirect()?).or_default() += 1;
        }
    }
    for i in 0..pages {
        let mut page = base.find_page(i as i32)?;
        if let Some(c) = page.get_dict("Contents")?.filter(|c| c.is_indirect().unwrap_or(false) && contents[&c.as_indirect().unwrap_or(0)] > 1) {
            let mut own = base.new_array()?;
            if c.is_array()? {
                for part in c.array_iter()?.filter_map(Result::ok) {
                    own.array_push(part)?;
                }
            } else {
                own.array_push(c)?;
            }
            page.dict_put("Contents", own)?;
        }
        if let Some(r) = resources(&page)?.filter(|r| r.is_indirect().unwrap_or(false) && res[&r.as_indirect().unwrap_or(0)] > 1) {
            let mut own = r.copy_dict()?;
            let keys: Vec<_> = own.dict_iter()?.filter_map(Result::ok).collect();
            for (key, value) in keys {
                if value.is_dict()? && !value.is_stream()? {
                    own.dict_put(key, value.copy_dict()?)?;
                }
            }
            page.dict_put("Resources", own)?;
        }
    }
    Ok(())
}

fn subtype_is(a: &PdfObject, names: &[&[u8]]) -> Result<bool, mupdf::Error> {
    Ok(a.get_dict("Subtype")?.is_some_and(|s| s.as_name().is_ok_and(|n| names.contains(&n.as_slice()))))
}

/// Sabitlemede sayfada kalan açıklama türleri: yapışkan not (ve açılır penceresi) ile bağlantı; gerisi sayfaya basılır.
pub(crate) const KEPT_ANNOTS: [&[u8]; 3] = [b"Text", b"Popup", b"Link"];

/// Ekranda görünmeyen (Hidden 2 / NoView 32 bayraklı, yalnız yazdırılan ya da gizli) widget olmayan açıklama: basılırsa ekranda görünür olurdu, açıklama kalır.
pub(crate) fn invisible_annot(a: &PdfObject) -> Result<bool, mupdf::Error> {
    Ok(!subtype_is(a, &[b"Widget"])? && a.get_dict("F")?.and_then(|f| f.as_int().ok()).is_some_and(|f| f & (2 | 32) != 0))
}

/// Yapışkan notları (ve açılır pencerelerini) `/Annots`tan geçici ayırıp bütün açıklamaları ve alanları sayfaya basar, notları geri koyar.
fn bake_keeping_notes(base: &mut PdfDocument, pages: usize) -> Result<(), mupdf::Error> {
    let mut stash: Vec<Vec<PdfObject>> = Vec::new();
    for i in 0..pages {
        let mut page = base.find_page(i as i32)?;
        let mut notes = Vec::new();
        if let Some(a) = page.get_dict("Annots")?.filter(|a| a.is_array().unwrap_or(false)) {
            if a.is_indirect()? {
                page.dict_put("Annots", a.copy_array()?)?;
            }
            let mut annots = page.get_dict("Annots")?.ok_or(mupdf::Error::InvalidArgument("annots".into()))?;
            for j in (0..annots.len()? as i32).rev() {
                let item = annots.get_array(j)?.ok_or(mupdf::Error::InvalidArgument("annots".into()))?;
                if subtype_is(&item, &[b"Text", b"Popup"])? || invisible_annot(&item)? {
                    notes.push(item);
                    annots.array_delete(j)?;
                }
            }
        }
        // Açılır pencere yalnız ebeveyni saklanan yapışkan notsa kalır; basılan açıklamanın penceresi düşer (`/Parent` basılan sözlüğü canlı tutmasın).
        let parents: Vec<i32> = notes.iter().filter(|n| !subtype_is(n, &[b"Popup"]).unwrap_or(false)).filter_map(|n| n.as_indirect().ok()).collect();
        notes.retain(|n| {
            !subtype_is(n, &[b"Popup"]).unwrap_or(false)
                || n.get_dict("Parent").ok().flatten().and_then(|p| p.as_indirect().ok()).is_some_and(|p| parents.contains(&p))
        });
        stash.push(notes);
    }
    // shortcut: MuPDF'nin sabitlemesi `/NoRotate` bayrağını dönük sayfada yok sayar; dosyada önceden bulunan NoRotate damgaları sabitlemeden sonra sayfayla döner. Gerçek dosyada görülürse ele alınır.
    base.bake(true, true)?;
    for (i, notes) in stash.into_iter().enumerate().filter(|(_, n)| !n.is_empty()) {
        let mut page = base.find_page(i as i32)?;
        if page.get_dict("Annots")?.is_none() {
            let fresh = base.new_array()?;
            page.dict_put("Annots", fresh)?;
        }
        let mut annots = page.get_dict("Annots")?.ok_or(mupdf::Error::InvalidArgument("annots".into()))?;
        for n in notes.into_iter().rev() {
            annots.array_push(n)?;
        }
    }
    Ok(())
}

/// MuPDF sabitlerken her kutunun görünümünü sayfa kaynaklarına `/XObject /Annot<nesne no>` adıyla koyar ve aynı adlı kaynağı ezer.
/// Sayfanın kendi çizimi bu adı zaten kullanıyorsa `true`.
// shortcut: flatten refuses pages whose resources already use MuPDF's /Annot<n> name; rename the resource instead if real forms hit this.
fn annot_name_clash(base: &PdfDocument, pages: usize) -> Result<bool, mupdf::Error> {
    for i in 0..pages {
        let page = base.find_page(i as i32)?;
        let Some(xobjects) = page.get_dict_inheritable("Resources")?.and_then(|r| r.get_dict("XObject").ok().flatten()) else { continue };
        let Some(annots) = page.get_dict("Annots")?.filter(|a| a.is_array().unwrap_or(false)) else { continue };
        for a in annots.array_iter()?.filter_map(Result::ok) {
            if let (Ok(x), false) = (a.as_indirect(), subtype_is(&a, &KEPT_ANNOTS)? || invisible_annot(&a)?) {
                if xobjects.get_dict(format!("Annot{x}").as_str())?.is_some() {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// Silmeli kaydın kilitli seçenekleri (Task 1 notu, "Bozuk Flate"): `decompress` + `compress`, böylece MuPDF'in çözemediği bozuk akış kuyruğu
/// dosyaya hiç yazılmaz. `compress_images` AÇIK: MuPDF görsel akışlarını açmadan ham kopyalar (dokunulmamış JPEG olduğu gibi kalır, Flate'e
/// dönüşüp büyümez); ham kopyanın bozuk Flate/LZW kuyruğu taşımaması için saf görsel codec'i olmayan görsel akışları `normalize_images` ile
/// önceden süzgeçsiz yeniden yazılır. `compress_fonts` kapalı: yazı tipi akışları açılıp yeniden sıkıştırılır.
pub(crate) fn final_options(keep: bool, redacting: bool) -> PdfWriteOptions {
    let mut o = PdfWriteOptions::default();
    o.set_encryption(if keep { Encryption::Keep } else { Encryption::None }).set_garbage_level(4).set_compress(true).set_incremental(false);
    if redacting {
        o.set_decompress(true).set_compress_images(true).set_compress_fonts(false);
    }
    o
}

/// Sözlüğü `/Type /Metadata /Subtype /XML` olan (XMP) akış mı; yazıcı bunları açmadan ham kopyalar.
pub(crate) fn is_xml_metadata(o: &PdfObject) -> Result<bool, mupdf::Error> {
    let is = |key: &str, want: &[u8]| -> Result<bool, mupdf::Error> { o.get_dict(key)?.map_or(Ok(false), |v| Ok(v.is_name()? && v.as_name()? == want)) };
    Ok(is("Type", b"Metadata")? && is("Subtype", b"XML")?)
}

/// Dolaylı olmayan (doğrudan) iç içe sözlük ve dizilerde `/Metadata` girdileri (XMP akışına gidenler) silinir.
fn strip_metadata(o: &mut PdfObject, depth: u8) -> Result<(), mupdf::Error> {
    if depth > 32 {
        return Ok(());
    }
    if o.is_dict()? {
        if let Some(m) = o.get_dict("Metadata")? {
            if is_xml_metadata(&m.resolve()?.unwrap_or(m))? {
                o.dict_delete("Metadata")?;
            }
        }
        for i in 0..o.dict_len()? as i32 {
            if let Some(mut v) = o.get_dict_val(i)? {
                if !v.is_indirect()? {
                    strip_metadata(&mut v, depth + 1)?;
                }
            }
        }
    } else if o.is_array()? {
        for i in 0..o.len()? as i32 {
            if let Some(mut v) = o.get_array(i)? {
                if !v.is_indirect()? {
                    strip_metadata(&mut v, depth + 1)?;
                }
            }
        }
    }
    Ok(())
}

/// Belge bilgisi temizliği: trailer `/Info` ve XMP akışına giden her `/Metadata` girdisi (katalog, sayfa, XObject, açıklama; iç içe doğrudan
/// sözlükler dahil) kalkar. Silinen akış yetim kalır ve `garbage 4` onu atar. Nesneler her seferinde numarasıyla yeniden alınır (kopya yazmaz).
fn clean_metadata(base: &PdfDocument) -> Result<(), mupdf::Error> {
    base.trailer()?.dict_delete("Info")?;
    for x in 1..base.xref_len()? as i32 {
        if let Some(mut o) = base.xref_object(x)? {
            strip_metadata(&mut o, 0)?;
        }
    }
    Ok(())
}

fn is_image_filter(n: &[u8]) -> bool {
    matches!(n, b"CCITTFaxDecode" | b"CCF" | b"DCTDecode" | b"DCT" | b"RunLengthDecode" | b"RL" | b"JBIG2Decode" | b"JPXDecode")
}

/// MuPDF yazıcısının `pdf_is_image_stream` ölçütü (pdf-write.c): `/Type /XObject /Subtype /Image`, süzgeç zincirinde bir görsel süzgeci ya da
/// `/Width` ile `/Height`. `compress_images` açıkken bu akışlar ham kopyalanır.
pub(crate) fn is_image_stream(o: &PdfObject) -> Result<bool, mupdf::Error> {
    let name = |key: &str, want: &[u8]| -> Result<bool, mupdf::Error> {
        match o.get_dict(key)? {
            Some(v) => Ok(v.is_name()? && v.as_name()? == want),
            None => Ok(false),
        }
    };
    if name("Type", b"XObject")? && name("Subtype", b"Image")? {
        return Ok(true);
    }
    if filter_names(o)?.iter().any(|n| is_image_filter(n)) {
        return Ok(true);
    }
    Ok(o.get_dict("Width")?.is_some() && o.get_dict("Height")?.is_some())
}

/// Süzgeç zinciri adları (tek ad ya da dizi).
pub(crate) fn filter_names(o: &PdfObject) -> Result<Vec<Vec<u8>>, mupdf::Error> {
    let Some(f) = o.get_dict("Filter")? else { return Ok(vec![]) };
    if f.is_name()? {
        return Ok(vec![f.as_name()?]);
    }
    let mut out = Vec::new();
    for i in 0..f.len()? {
        if let Some(n) = f.get_array(i as i32)?.filter(|n| n.is_name().unwrap_or(false)) {
            out.push(n.as_name()?);
        }
    }
    Ok(out)
}

/// Çözülmeyen (ham kopyalanan) saf görsel codec'leri: DCT, CCITT, JBIG2, JPX.
pub(crate) fn is_codec_filter(n: &[u8]) -> bool {
    matches!(n, b"CCITTFaxDecode" | b"CCF" | b"DCTDecode" | b"DCT" | b"JBIG2Decode" | b"JPXDecode")
}

/// `compress_images` açıkken MuPDF görsel akışlarını ham kopyalar. Zinciri tek bir saf görsel codec'i (DCT, CCITT, JBIG2) olmayan görseller
/// (Flate, LZW, ASCII, RunLength ya da karma zincir) burada süzgeçsiz yeniden yazılır (`/Filter` ve `/DecodeParms` düşer; yazıcı taze sıkıştırır),
/// böylece bozuk kuyruk ham kopyalanmaz. Tek JPX ve süzgeçsiz görsele dokunulmaz; JPX zinciri doğrulamada reddedilir.
// shortcut: `[/FlateDecode /DCTDecode]` gibi karma zincir görsel codec'i dahil tam çözülür (yalnız dış süzgeçleri çözüp DCT baytlarını korumak için
// API yok); nadir durum, dosya büyüyebilir.
fn normalize_images(base: &mut PdfDocument) -> Result<(), mupdf::Error> {
    for x in 1..base.xref_len()? as i32 {
        let mut ind = base.new_indirect(x, 0)?;
        let Some(o) = ind.resolve()? else { continue };
        if !o.is_dict()? || !ind.is_stream()? || !is_image_stream(&o)? {
            continue;
        }
        let names = filter_names(&o)?;
        if names.is_empty() || names.iter().any(|n| n == b"JPXDecode") || (names.len() == 1 && is_codec_filter(&names[0])) {
            continue;
        }
        let data = ind.read_stream()?;
        ind.write_stream_buffer(&mupdf::Buffer::from_bytes(&data)?)?;
    }
    Ok(())
}

/// Temizlik kapalıyken XMP süzgeçsiz yeniden yazılır: yazıcı XMP'yi açmadan ham kopyalar, bozuk Flate kuyruğu kalırdı; süzgeçsizken ham bayt =
/// çözülmüş bayt olur ve iki tarama her şeyi görür.
fn unfilter_xmp(base: &mut PdfDocument) -> Result<(), mupdf::Error> {
    for x in 1..base.xref_len()? as i32 {
        let mut ind = base.new_indirect(x, 0)?;
        if ind.resolve()?.is_some_and(|o| is_xml_metadata(&o).unwrap_or(false)) && ind.is_stream()? {
            let data = ind.read_stream()?;
            ind.write_stream_buffer(&mupdf::Buffer::from_bytes(&data)?)?;
        }
    }
    Ok(())
}

fn base_source(ws: &Workspace, req: &WriteRequest) -> usize {
    ws.base_source(&req.pages) as usize
}

pub(crate) fn check_estimate(cancelled: Option<&AtomicBool>) -> Result<(), CoreError> {
    if cancelled.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        Err(CoreError::Cancelled)
    } else {
        Ok(())
    }
}

fn build(ws: &Workspace, req: &WriteRequest, _hooks: &Hooks, check_off_page: bool, verify_output: bool, cancelled: Option<&AtomicBool>) -> Result<(PdfDocument, Built), CoreError> {
    check_estimate(cancelled)?;
    let bi = base_source(ws, req);
    let (mut base, encrypted) = open_fresh(&ws.sources[bi])?;
    let pb = bi as u32;
    let n0 = base.page_count().map_err(pdf_err)? as usize;
    // Yedek denetim yalnızca sayfa silinirse çalışır (silme yoksa sızacak bir şey yoktur). Taban: değişmemiş
    // kopya çöp toplamayla belleğe yazılır; yalnız ulaşılabilir, ağaç dışı sayfa nesneleri sayılır
    // (artımlı güncellemelerden kalan ulaşılamaz eski sayfalar payı şişirmesin).
    let used: HashSet<u32> = req.pages.iter().filter(|r| r.source == pb).map(|r| r.page).collect();
    let baseline_orphans = if !verify_output || (0..n0 as u32).all(|p| used.contains(&p)) {
        None
    } else {
        let mut o = PdfWriteOptions::default();
        // Şifreli belgenin açık metni diske inmez: geçici dosya kaynağın şifresini korur.
        o.set_encryption(if encrypted { Encryption::Keep } else { Encryption::None }).set_garbage_level(4).set_incremental(false);
        // Bellek yerine geçici dosya: bellek içi yazım + `from_bytes` yolu eşzamanlı testlerde aralıklı çöküyordu (SIGSEGV).
        // `scratch` `copy`'den önce bildirilir, yani dosya kapandıktan sonra silinir.
        let scratch = create_temp(&req.target)?;
        // Ayrı kopya: taban belgenin kaydetme durumu asıl yazımı etkilememeli.
        let (plain, _) = open_fresh(&ws.sources[bi])?;
        plain.save_with_options(scratch.path.to_str().ok_or_else(|| internal("path is not valid UTF-8"))?, o).map_err(pdf_err)?;
        #[cfg(test)]
        if let Some(h) = _hooks.scratch_written {
            h(&scratch.path);
        }
        let mut copy = PdfDocument::open(scratch.path.to_str().ok_or_else(|| internal("path is not valid UTF-8"))?).map_err(pdf_err)?;
        authenticate(&mut copy, ws.sources[bi].password.as_ref())?;
        let mut typed_in_tree = 0usize;
        for i in 0..copy.page_count().map_err(pdf_err)? {
            if is_page(&copy.load_pdf_page(i).map_err(pdf_err)?.object()) {
                typed_in_tree += 1;
            }
        }
        Some(count_page_objects(&copy).map_err(pdf_err)?.saturating_sub(typed_in_tree))
    };
    // shortcut: yer imi okunamazsa yok sayılır (yazım engellenmez); bozuk yer imi nadir.
    let base_outlines = base.outlines().unwrap_or_default();
    if req.merge {
        page_info_read::bake_file_layers(&base).map_err(pdf_err)?;
    }

    // Kaynak 0'ın her sayfasının ilk kullanımı tabandaki sayfadır; sonraki kullanımlar ve diğer kaynaklar aktarılır.
    let mut used_base = vec![false; n0];
    let mut foreign: HashMap<u32, PdfDocument> = HashMap::new();
    let mut ids: Vec<usize> = Vec::with_capacity(req.pages.len());
    let mut first_pos: HashMap<(u32, u32), usize> = HashMap::new();
    let mut appended = 0usize;
    // Aktarılan çıktı sayfası → (kaynak açıklama nesnesi → çıktıdaki nesne).
    let mut copied: HashMap<usize, HashMap<i32, PdfObject>> = HashMap::new();
    let mut warnings: Vec<WriteWarning> = Vec::new();
    let mut used_encrypted = encrypted && req.pages.iter().any(|r| r.source == pb);
    for (pos, pr) in req.pages.iter().enumerate() {
        check_estimate(cancelled)?;
        let p = pr.page as usize;
        if pr.source == pb && !used_base[p] {
            used_base[p] = true;
            ids.push(p);
        } else {
            if let std::collections::hash_map::Entry::Vacant(e) = foreign.entry(pr.source) {
                let (d, enc) = open_fresh(&ws.sources[pr.source as usize])?;
                if req.merge {
                    page_info_read::bake_file_layers(&d).map_err(pdf_err)?;
                }
                used_encrypted |= enc;
                e.insert(d);
            }
            // shortcut: sayfa başına ayrı aktarma haritası; yinelenen kaynaklar garbage 4 ile birleşir. Dosya büyürse ortak harita (pdf_graft_mapped_page) açılır.
            let opts = InsertPdfOptions { source_pages: PageSelection::Pages(vec![p]), ..Default::default() };
            base.insert_pdf(&foreign[&pr.source], opts).map_err(pdf_err)?;
            let (had_widgets, mapping) = copy_annots(&mut base, &foreign[&pr.source], p, n0 + appended).map_err(pdf_err)?;
            copied.insert(pos, mapping);
            if had_widgets && !warnings.contains(&WriteWarning::FormFieldsDropped) {
                warnings.push(WriteWarning::FormFieldsDropped);
            }
            ids.push(n0 + appended);
            appended += 1;
        }
        first_pos.entry((pr.source, pr.page)).or_insert(pos);
    }

    // Silinen sayfalara giden bağlantılar düşer; yoksa silinen sayfa bağlantı üzerinden dosyada kalır.
    let deleted: Vec<usize> = (0..n0).filter(|&p| !used_base[p]).collect();
    if !deleted.is_empty() {
        let dead = deleted
            .iter()
            .map(|&p| base.find_page(p as i32).and_then(|o| o.as_indirect()))
            .collect::<Result<HashSet<_>, _>>()
            .map_err(pdf_err)?;
        let mut dead_annots = HashSet::new();
        for &p in &deleted {
            check_estimate(cancelled)?;
            let page = base.find_page(p as i32).map_err(pdf_err)?;
            if let Some(annots) = page.get_dict("Annots").map_err(pdf_err)? {
                for j in 0..annots.len().map_err(pdf_err)? {
                    if let Some(a) = annots.get_array(j as i32).map_err(pdf_err)? {
                        if a.is_indirect().map_err(pdf_err)? {
                            dead_annots.insert(a.as_indirect().map_err(pdf_err)?);
                        }
                    }
                }
            }
        }
        for p in (0..n0).filter(|&p| used_base[p]) {
            check_estimate(cancelled)?;
            strip_dead_refs(&base.find_page(p as i32).map_err(pdf_err)?, &dead, &dead_annots).map_err(pdf_err)?;
        }
        if scrub_catalog(&base, &dead, &dead_annots).map_err(pdf_err)? {
            warnings.push(WriteWarning::TagsRemoved);
        }
        base.delete_pages(PageSelection::Pages(deleted)).map_err(pdf_err)?;
    }
    let mut cur: Vec<usize> = (0..n0).filter(|&p| used_base[p]).chain(n0..n0 + appended).collect();
    for (target, &want) in ids.iter().enumerate() {
        let from = cur.iter().position(|&p| p == want).ok_or_else(|| internal("page order"))?;
        if from != target {
            base.move_page(from, target).map_err(pdf_err)?;
            let v = cur.remove(from);
            cur.insert(target, v);
        }
    }

    let mut rotations = Vec::with_capacity(req.pages.len());
    let mut cleaned_text = HashMap::new();
    let mut removed_settings = HashSet::new();
    for (i, pr) in req.pages.iter().enumerate() {
        check_estimate(cancelled)?;
        let mut page = base.load_pdf_page(i as i32).map_err(pdf_err)?;
        let orig = page.rotation().map_err(pdf_err)?;
        if pr.rotation == 0 {
            rotations.push(orig);
        } else {
            let new = add_rotation(orig, pr.rotation as i32);
            page.set_rotation(new).map_err(pdf_err)?;
            rotations.push(new);
        }
        if let Some(info) = &req.page_info {
            let mut object = page.object();
            let mut removed = false;
            if let Some(json) = ws.sources[pr.source as usize].page_info_settings.as_deref() {
                removed_settings.insert(json);
                removed |= page_info_read::remove_file_page(&mut base, &mut object, json).map_err(pdf_err)?;
            }
            if info.foreign() {
                removed |= page_info_read::remove_foreign(&base, &mut object).map_err(pdf_err)?;
            }
            if removed && verify_output {
                drop(page);
                let index = i as i32;
                cleaned_text.insert(i, (page_text(&base, index)?, page_text_without_annots(&base, index)?));
            }
        }
    }
    if req.page_info.is_some() {
        removed_settings.extend(ws.sources[bi].page_info_settings.as_deref());
        for json in removed_settings {
            page_info_read::remove_file_catalog(&base, json).map_err(pdf_err)?;
        }
    }

    // Alan ve ekleme görünümleri tek yazı tipi önbelleğini paylaşır: yazı tipi bir kez gömülür ve alt kümeleme iki geçişin
    // kullandığı harflerin birleşimi üzerinden bir kez yapılır (yoksa biri ötekinin harflerini siler).
    let mut faces = ws.fonts.borrow_mut();
    let mut fonts = FontCache::new(&mut faces, &base);
    let fields = match req.fields.as_deref() {
        Some(snapshot) => crate::fields_write::write_values(ws, &req.pages, &ids, n0, bi, snapshot, &mut base, &mut fonts, {
            #[cfg(test)]
            let corrupt = _hooks.corrupt_field;
            #[cfg(not(test))]
            let corrupt = false;
            corrupt
        }, req.flatten)?,
        None if req.flatten => crate::fields_write::write_values(ws, &req.pages, &ids, n0, bi, &Default::default(), &mut base, &mut fonts, false, true)?,
        None => Default::default(),
    };
    let (marks, marks_missing, marked_boxes) = write_marks(ws, req, &mut base, &copied, &mut fonts, _hooks, cancelled)?;
    let has_bake = marked_boxes.iter().any(|page| !page.is_empty());
    let retained_annots = if has_bake { bake_edit_boxes(&mut base, &marked_boxes, _hooks)? } else { Vec::new() };
    // Sabitleme eklemelerden sonra: bekleyen ✓/mürekkep/metin kutuları ve dosyadaki işaretler de sayfaya basılır (yapışkan notlar hariç).
    if req.flatten {
        if req.redactions.is_some() {
            let scratch = create_temp(&req.target)?;
            let path = scratch.path.to_str().ok_or(CoreError::RedactVerifyFailed)?;
            let mut options = PdfWriteOptions::default();
            options.set_encryption(if encrypted { Encryption::Keep } else { Encryption::None }).set_incremental(false);
            base.save_with_options(path, options).map_err(|_| CoreError::RedactVerifyFailed)?;
            let mut checkpoint = PdfDocument::open(path).map_err(|_| CoreError::RedactVerifyFailed)?;
            authenticate(&mut checkpoint, ws.sources[bi].password.as_ref()).map_err(|_| CoreError::RedactVerifyFailed)?;
            crate::redact_verify::check_areas(req, &checkpoint, &rotations)?;
        }
        unshare_pages(&mut base, req.pages.len()).map_err(pdf_err)?;
        if annot_name_clash(&base, req.pages.len()).map_err(pdf_err)? {
            return Err(CoreError::FormVerifyFailed);
        }
        bake_keeping_notes(&mut base, req.pages.len()).map_err(pdf_err)?;
        base.catalog().and_then(|mut c| c.dict_delete("AcroForm")).map_err(pdf_err)?;
    }
    let mut page_info = match req.page_info.as_ref().filter(|info| info.has_overlay()) {
        Some(info) => page_info_write::write(&mut base, &mut fonts, &ws.mark_store.images, info).map_err(pdf_err)?,
        None => Default::default(),
    };
    // Yalnız bizim gömdüğümüz yazı tipleri alt kümeye iner (belgenin kendi yazı tiplerine dokunulmaz); bütün sayfalar taranır,
    // ortak kullanılan yazı tipi başka sayfadan harf kaybetmesin. Başarısızlıkta kayıt güvenle başarısız olur.
    let font_files = fonts.font_file_objects().map_err(pdf_err)?;
    if !font_files.is_empty() {
        let fail = if req.marks.as_ref().is_some_and(|m| !m.is_empty()) { CoreError::MarksVerifyFailed } else { CoreError::FormVerifyFailed };
        base.subset_fonts(&[], &font_files).map_err(|_| fail)?;
    }
    if (fields.missing || marks_missing || page_info.missing) && !warnings.contains(&WriteWarning::FontFallback) {
        warnings.push(WriteWarning::FontFallback);
    }

    match &req.outline {
        OutlinePolicy::Remap => {
            if !base_outlines.is_empty() {
                let f = |p: u32| first_pos.get(&(pb, p)).map(|&x| x as u32);
                base.set_outlines(&remap(base_outlines, &f)).map_err(pdf_err)?;
            }
        }
        OutlinePolicy::PerEntry(entries) => {
            let mut base_outlines = Some(base_outlines);
            let mut top = Vec::new();
            for e in entries {
                // Taban sayfaları yalnız kaynağın ilk girişinde kullanılır; yinelenen girişin yer imleri taze açılan kopyadan okunur.
                let items = match (e.source == pb).then(|| base_outlines.take()).flatten() {
                    Some(items) => items,
                    None => foreign.get(&e.source).and_then(|d| d.outlines().ok()).unwrap_or_default(),
                };
                let start = e.start;
                let f = |p: u32| Some(start + p);
                let dest = LinkDestination { loc: Location { chapter: 0, page_in_chapter: start, page_number: start }, kind: DestinationKind::Fit };
                top.push(Outline { title: e.name.clone(), uri: None, dest: Some(dest), down: remap(items, &f) });
            }
            base.set_outlines(&top).map_err(pdf_err)?;
        }
    }

    let redacting = req.redactions.is_some();
    if req.clean_metadata {
        clean_metadata(&base).map_err(pdf_err)?;
    } else if redacting || check_off_page {
        unfilter_xmp(&mut base).map_err(pdf_err)?;
    }
    if redacting {
        normalize_images(&mut base).map_err(pdf_err)?;
    }
    #[cfg(test)]
    if _hooks.shift_crop {
        shift_crops(&mut base, req.pages.len()).map_err(pdf_err)?;
    }
    #[cfg(test)]
    if _hooks.leak_redacted {
        leak_first_removed(&mut base, req).map_err(pdf_err)?;
    }
    if used_encrypted && !req.keep_encryption {
        warnings.push(WriteWarning::EncryptionRemoved);
    }
    if verify_output {
        for (index, expected) in page_info.pages.iter_mut().enumerate().filter(|(_, expected)| expected.has_text()) {
            expected.rendered_text = Some(page_text_without_annots(&base, index as i32)?);
        }
    }
    Ok((base, Built { rotations, warnings, baseline_orphans, marks, retained_annots, fields, page_info, cleaned_text }))
}

fn authenticate(doc: &mut PdfDocument, password: Option<&Secret>) -> Result<(), CoreError> {
    if doc.needs_password().map_err(pdf_err)? {
        let pw = password.ok_or(CoreError::NeedsPassword)?;
        if !doc.authenticate(pw.as_str()).map_err(pdf_err)? {
            return Err(CoreError::WrongPassword);
        }
    }
    Ok(())
}

fn encode(
    (mut base, mut built): (PdfDocument, Built),
    req: &WriteRequest,
    source: &Source,
    security: &OutputSecurity,
    verify_redactions: bool,
    compress: Option<CompressLevel>,
    cancelled: Option<&AtomicBool>,
) -> Result<(PdfDocument, PdfWriteOptions, Built), CoreError> {
    check_estimate(cancelled)?;
    let redacting = req.redactions.is_some();
    let mut options = final_options(false, redacting);
    security.options(&mut options);
    if compress.is_some() {
        options.set_use_objstms(!verify_redactions);
        for index in 0..base.page_count().map_err(pdf_err)? {
            check_estimate(cancelled)?;
            base.find_page(index).and_then(|mut page| page.dict_delete("Thumb")).map_err(pdf_err)?;
        }
    }
    let page_info_image = req.page_info.as_deref().is_some_and(page_info_write::PageInfoOutput::has_removable_image);
    if let Some(rewrite) = compress.and_then(CompressLevel::rewrite) {
        let rewritten = base.rewrite_images_cancellable(&rewrite, cancelled);
        check_estimate(cancelled)?;
        rewritten.map_err(pdf_err)?;
        if page_info_image {
            let json = built.page_info.settings.as_deref().ok_or(CoreError::VerifyFailed)?;
            page_info_write::link_rewritten_image(&base, json).map_err(pdf_err)?;
        }
        // Ortak Resources içindeki yazı tipleri garbage 4 öncesinde yeniden açılarak korunur.
        let mut intermediate = PdfWriteOptions::default();
        intermediate.set_garbage_level(1).set_encryption(if source.encryption.is_some() { Encryption::Keep } else { Encryption::None });
        base = base.reopen_with_options(intermediate).map_err(pdf_err)?;
        authenticate(&mut base, source.password.as_ref())?;
    }
    if page_info_image {
        // İlk yazım nesneleri taşır; ikinci yazım JSON ve PDF başvurusunu aynı numarada tutar.
        let mut intermediate = final_options(source.encryption.is_some(), redacting);
        intermediate.set_use_objstms(false);
        base = base.reopen_with_options(intermediate).map_err(pdf_err)?;
        authenticate(&mut base, source.password.as_ref())?;
        let json = built.page_info.settings.as_deref().ok_or(CoreError::VerifyFailed)?;
        built.page_info.settings = Some(page_info_write::fix_image_number(&base, json).map_err(pdf_err)?);
        options.set_garbage_level(1);
    }
    check_estimate(cancelled)?;
    Ok((base, options, built))
}

fn estimate_trial(
    ws: &Workspace, req: &WriteRequest, verify_redactions: bool, cancelled: &AtomicBool,
    compress: Option<CompressLevel>,
) -> Result<(u64, usize, u64), CoreError> {
    let source = &ws.sources[base_source(ws, req)];
    let security = OutputSecurity::new(None, req.keep_encryption, &ws.encryption_policy, source.encryption.as_ref())?;
    let built = build(ws, req, &Hooks::default(), verify_redactions, false, Some(cancelled))?;
    let (base, options, _) = encode(built, req, source, &security, verify_redactions, compress, Some(cancelled))?;
    let measured = base.measure_write(options).map_err(pdf_err)?;
    check_estimate(Some(cancelled))?;
    Ok(measured)
}

const ESTIMATE_SAMPLE: usize = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CompressionEstimate {
    pub bytes: u64,
    pub plain_bytes: u64,
}

pub(crate) fn estimate(ws: &Workspace, mut req: WriteRequest, verify_redactions: bool, cancelled: &AtomicBool) -> Result<CompressionEstimate, CoreError> {
    validate(ws, &req)?;
    let plain_bytes = estimate_trial(ws, &req, verify_redactions, cancelled, None)?.0;
    let result = |bytes: u64| Ok(CompressionEstimate { bytes: bytes.min(plain_bytes), plain_bytes });
    let rewrite = req.options.compress.filter(|level| *level != CompressLevel::Light);
    let large = req.pages.len() > ESTIMATE_SAMPLE && rewrite.is_some();
    let trial = |req: &WriteRequest, level| {
        estimate_trial(ws, req, verify_redactions, cancelled, Some(level))
    };
    let (light_bytes, image_count, image_bytes) = trial(&req, CompressLevel::Light)?;
    let Some(rewrite) = rewrite else { return result(light_bytes) };
    if !large || image_count <= ESTIMATE_SAMPLE {
        // Aynı görseli paylaşan sayfalarda yeniden kodlama yükü benzersiz nesne sayısına bağlıdır.
        return result(light_bytes.min(trial(&req, rewrite)?.0));
    }
    req.pages.truncate(ESTIMATE_SAMPLE);
    if let Some(info) = &mut req.page_info {
        info.truncate(ESTIMATE_SAMPLE);
    }
    req.redactions = ws.pending_redactions(&req.pages);
    let (sample, _, sample_images) = trial(&req, CompressLevel::Light)?;
    if sample_images == 0 {
        return result(light_bytes);
    }
    let (rewritten, _, rewritten_images) = trial(&req, rewrite)?;
    let image_saving = i128::from(sample_images) - i128::from(rewritten_images);
    let structure_saving = i128::from(sample) - i128::from(rewritten) - image_saving;
    let saving = image_saving * i128::from(image_bytes) / i128::from(sample_images) + structure_saving;
    result(light_bytes - saving.clamp(0, i128::from(light_bytes.saturating_sub(1))) as u64)
}

pub(crate) fn save_pdf(base: &PdfDocument, options: PdfWriteOptions, path: &Path) -> Result<u64, CoreError> {
    let utf8 = path.to_str().ok_or_else(|| internal("path is not valid UTF-8"))?;
    base.save_with_options(utf8, options).map_err(|e| {
        let m = e.to_string().to_lowercase();
        if m.contains("no space") || m.contains("disk full") {
            CoreError::DiskFull
        } else {
            internal("write failed")
        }
    })?;
    Ok(std::fs::metadata(path).map_err(|e| io_err(&e))?.len())
}

#[cfg(test)]
/// Test kancası: sayfa kutuları (`/MediaBox` ve `/CropBox`) 5 pt sağa kayar: boyut aynı, harfler sayfa kutusuna göre kayar.
fn shift_crops(base: &mut PdfDocument, pages: usize) -> Result<(), mupdf::Error> {
    for i in 0..pages {
        let mut page = base.find_page(i as i32)?;
        let b = page.get_dict_inheritable("CropBox")?.or(page.get_dict_inheritable("MediaBox")?).ok_or(mupdf::Error::InvalidArgument("box".into()))?;
        for key in ["MediaBox", "CropBox"] {
            let mut shifted = base.new_array()?;
            for k in 0..4 {
                let v = b.get_array(k)?.ok_or(mupdf::Error::InvalidArgument("box".into()))?.as_float()?;
                shifted.array_push(PdfObject::new_real(if k % 2 == 0 { v + 5. } else { v })?)?;
            }
            page.dict_put(key, shifted)?;
        }
    }
    Ok(())
}

#[cfg(test)]
/// Test kancası: silinen ilk dizgi `/Info /Subject`'e yazılır; belge bilgisi yoksa katalogdaki bir ek dosya tanımının `/Desc`'ine.
fn leak_first_removed(base: &mut PdfDocument, req: &WriteRequest) -> Result<(), mupdf::Error> {
    let Some(text) = req.redactions.as_ref().and_then(|r| r.iter().find_map(|a| a.removed.first().cloned())) else { return Ok(()) };
    let trailer = base.trailer()?;
    if let Some(mut info) = trailer.get_dict("Info")? {
        return info.dict_put("Subject", PdfObject::new_string(&text)?);
    }
    let mut spec = base.new_dict()?;
    spec.dict_put("UF", PdfObject::new_string("a.txt")?)?;
    spec.dict_put("Desc", PdfObject::new_string(&text)?)?;
    let added = base.add_object(&spec)?;
    let mut list = base.new_array()?;
    list.array_push(added)?;
    base.catalog()?.dict_put("AF", list)
}

/// Anlık görüntüdeki eklemeleri çıktı sayfalarına yazar. Dönüş: sayfa başına beklenenler ve eksik harf var mı.
type WrittenMarks = (Vec<Option<Expected>>, bool, Vec<Vec<i32>>);

fn write_marks(
    ws: &Workspace,
    req: &WriteRequest,
    base: &mut PdfDocument,
    copied: &HashMap<usize, HashMap<i32, PdfObject>>,
    fonts: &mut FontCache,
    _hooks: &Hooks,
    cancelled: Option<&AtomicBool>,
) -> Result<WrittenMarks, CoreError> {
    let mut expected = vec![None; req.pages.len()];
    let mut marked = vec![Vec::new(); req.pages.len()];
    let Some(snapshot) = req.marks.as_ref().filter(|s| !s.is_empty()) else { return Ok((expected, false, marked)) };
    let mut missing = false;
    {
        for (i, pr) in req.pages.iter().enumerate() {
            check_estimate(cancelled)?;
            let key = (pr.source, pr.page);
            let Some(marks) = snapshot.get(&key) else { continue };
            let src = &ws.sources[pr.source as usize];
            let reloaded;
            let originals: HashMap<i32, &Mark> = match ws.mark_store.file.get(&key) {
                Some(file) => file
                    .iter()
                    .filter_map(|p| match p.origin {
                        Origin::File { obj } => Some((obj, &p.mark)),
                        Origin::New => None,
                    })
                    .collect(),
                None => {
                    // Önbellek kayıt sırasında sıfırlanmış olabilir: dosyadan yeniden okunur.
                    reloaded = crate::marks_read::read(&src.doc, pr.page, src.sizes[pr.page as usize])?;
                    reloaded.marks.iter().map(|(obj, mark)| (*obj, mark)).collect()
                }
            };
            let mut state = DrawState::for_save();
            #[cfg(test)]
            { state.force_original_embed_fail = _hooks.force_original_embed_fail; }
            let page_expected = write_page_marks(base, i as i32, marks, &originals, copied.get(&i), &ws.mark_store.images, fonts, &mut state)?;
            if state.failed > 0 {
                return Err(CoreError::MarkWriteFailed(i as u32));
            }
            expected[i] = Some(page_expected);
            missing |= state.missing_glyphs;
            marked[i] = state.marked_boxes;
        }
    }
    #[cfg(test)]
    if _hooks.drop_annot {
        if let Some(i) = expected.iter().position(Option::is_some) {
            crate::marks_write::drop_last_supported(base, i as i32).map_err(pdf_err)?;
        }
    }
    #[cfg(test)]
    if _hooks.drop_image_xobject {
        if let Some((i, name)) = expected.iter().enumerate().find_map(|(i, e)| e.as_ref()?.images.first().map(|n| (i, n.clone()))) {
            let page = base.find_page(i as i32).map_err(pdf_err)?;
            if let Some(mut xobjects) = page.get_dict_inheritable("Resources").map_err(pdf_err)?.and_then(|r| r.get_dict("XObject").ok().flatten()) {
                xobjects.dict_delete(name.as_str()).map_err(pdf_err)?;
            }
        }
    }
    Ok((expected, missing, marked))
}

fn is_page(o: &PdfObject) -> bool {
    o.get_dict("Type").ok().flatten().is_some_and(|t| t.as_name().is_ok_and(|n| n == b"Page"))
}

/// Belgedeki (xref'te bulunan) `/Type /Page` nesnelerinin sayısı; sayfa ağacında olsun olmasın.
fn count_page_objects(doc: &PdfDocument) -> Result<usize, mupdf::Error> {
    let mut n = 0;
    for x in 1..doc.xref_len()? as i32 {
        if doc.xref_object(x).ok().flatten().is_some_and(|o| is_page(&o)) {
            n += 1;
        }
    }
    Ok(n)
}

fn page_text(doc: &mupdf::Document, i: i32) -> Result<String, CoreError> {
    doc.load_page(i).and_then(|p| p.to_text_page(TextPageFlags::empty())).and_then(|t| t.to_text()).map_err(pdf_err)
}

/// Açıklamalar çıkarılmış sayfa metni: eklenen açıklama metni karşılaştırmaya girmez.
fn page_text_without_annots(doc: &mupdf::Document, i: i32) -> Result<String, CoreError> {
    doc.load_page(i)
        .and_then(|p| p.to_display_list(false))
        .and_then(|l| l.to_text_page(TextPageFlags::empty()))
        .and_then(|t| t.to_text())
        .map_err(pdf_err)
}

/// Dönük sayfada okuma sırası değişebilir; o durumda boşluksuz karakter çoklu kümesi karşılaştırılır.
fn same_text(a: &str, b: &str, rotated: bool) -> bool {
    if rotated {
        let norm = |s: &str| {
            let mut c: Vec<char> = s.chars().filter(|c| !c.is_whitespace()).collect();
            c.sort_unstable();
            c
        };
        norm(a) == norm(b)
    } else {
        a.split_whitespace().eq(b.split_whitespace())
    }
}

#[cfg(test)]
pub(crate) fn words_contained_for_test(want: &str, got: &str) -> bool {
    words_contained(want, got)
}

/// `want`teki her sözcük `got`ta en az o kadar geçiyor mu.
// shortcut: yerleştirilen metin kutusu var olan sözcüğün hemen yanına konunca MuPDF ikisini birleştirir ("Total"+"Due" → "TotalDue"); önce tam
// sözcük eşleşmeleri tüketilir, bulunamayanlar kalan sözcüklerin içinde alt dize olarak aranır ve eşleşen parça da tüketilir (aynı yazı iki kez sayılmaz).
fn words_contained(want: &str, got: &str) -> bool {
    let mut left: Vec<String> = got.split_whitespace().map(str::to_owned).collect();
    let mut rest = Vec::new();
    for w in want.split_whitespace() {
        match left.iter().position(|t| t == w) {
            Some(i) => {
                left.swap_remove(i);
            }
            None => rest.push(w),
        }
    }
    rest.into_iter().all(|w| match left.iter().position(|t| t.contains(w)) {
        Some(i) => {
            let t = left.swap_remove(i);
            let at = t.find(w).unwrap_or(0);
            left.extend([t[..at].to_owned(), t[at + w.len()..].to_owned()].into_iter().filter(|p| !p.is_empty()));
            true
        }
        None => false,
    })
}

fn close(a: SizePt, b: SizePt) -> bool {
    (a.width - b.width).abs() < 0.5 && (a.height - b.height).abs() < 0.5
}

fn contains_chars(want: &str, got: &str) -> bool {
    let mut counts = HashMap::<char, usize>::new();
    for c in want.chars().filter(|c| !c.is_whitespace()) {
        *counts.entry(c).or_default() += 1;
    }
    for c in got.chars() {
        if let Some(left) = counts.get_mut(&c) {
            *left = left.saturating_sub(1);
        }
    }
    counts.values().all(|&left| left == 0)
}

fn expected_baked_text(text: &str) -> String {
    let mut expected = String::new();
    // Çizim denetim karakterlerini atlar, çıkarım bağlı harfleri açar.
    for c in crate::render::marks_draw::nfc(text).chars().filter(|c| !c.is_whitespace() && !c.is_control()) {
        let ligature = match c {
            '\u{fb00}' => "ff",
            '\u{fb01}' => "fi",
            '\u{fb02}' => "fl",
            '\u{fb03}' => "ffi",
            '\u{fb04}' => "ffl",
            '\u{fb05}' | '\u{fb06}' => "st",
            _ => {
                expected.push(c);
                continue;
            }
        };
        expected.push_str(ligature);
    }
    expected
}

fn check_baked_text(
    out: &PdfDocument, i: usize, size: SizePt, rotation: i32, boxes: &[(String, crate::RectPt)],
) -> Result<(), CoreError> {
    let doc = Document { inner: mupdf::Document::clone(out), pages: i as u32 + 1 };
    let back = (360 - rotation.rem_euclid(360)) as u16 % 360;
    let lines = doc.page_text_with_flags(i as u32, size, back, false, TextPageFlags::IGNORE_ACTUALTEXT)
        .map_err(|_| CoreError::MarksVerifyFailed)?;
    for (text, rect) in boxes {
        let mut in_area = String::new();
        for line in &lines {
            for ch in &line.chars {
                let x = (ch.quad.ul.x + ch.quad.lr.x) / 2.;
                let y = (ch.quad.ul.y + ch.quad.lr.y) / 2.;
                if !ch.c.is_whitespace() && x >= rect.x && x <= rect.x + rect.w && y >= rect.y && y <= rect.y + rect.h {
                    in_area.push(ch.c);
                }
            }
        }
        if !in_area.contains(text.as_str()) {
            return Err(CoreError::MarksVerifyFailed);
        }
    }
    Ok(())
}

/// Sayfa kaynaklarında `name` adlı XObject bir görsel mi.
fn is_page_image(page: &PdfObject, name: &str) -> bool {
    let subtype = || -> Result<Option<PdfObject>, mupdf::Error> {
        let Some(resources) = page.get_dict_inheritable("Resources")? else { return Ok(None) };
        let Some(xobjects) = resources.get_dict("XObject")? else { return Ok(None) };
        let Some(item) = xobjects.get_dict(name)? else { return Ok(None) };
        item.get_dict("Subtype")
    };
    subtype().ok().flatten().is_some_and(|s| s.as_name().is_ok_and(|n| n == b"Image"))
}

/// Geçici dosyayı yeniden açar; sayfa sayısı, her sayfanın metni, boyutu ve `/Rotate` değeri beklenenle eşleşmeli.
fn verify(ws: &Workspace, req: &WriteRequest, tmp: &Path, built: &Built, security: &OutputSecurity, control: &mut WriteControl<'_, '_>, off_page: &[crate::drafts::Applied]) -> Result<EncryptionPolicy, CoreError> {
    #[cfg(test)]
    let _hooks = control.hooks;
    #[cfg(test)]
    if _hooks.force_verify_fail {
        return Err(CoreError::VerifyFailed);
    }
    let utf8 = tmp.to_str().ok_or_else(|| internal("path is not valid UTF-8"))?;
    let mut out = PdfDocument::open(utf8).map_err(|_| CoreError::VerifyFailed)?;
    let policy = security.verify(&mut out)?;
    let v = |_: mupdf::Error| CoreError::VerifyFailed;
    if out.page_count().map_err(v)? as usize != req.pages.len() {
        return Err(CoreError::VerifyFailed);
    }
    let has_bake = !built.retained_annots.is_empty();
    let clean = if built.page_info.pages.iter().any(|page| !page.forms.is_empty()) {
        let mut clean = PdfDocument::open(utf8).map_err(v)?;
        security.verify(&mut clean)?;
        Some(clean)
    } else {
        None
    };
    if has_bake && !req.flatten && clean.is_none() {
        crate::redact_verify::check_areas(req, &out, &built.rotations)?;
    }
    let layer = if built.page_info.pages.iter().any(|page| page.blocks > 0) {
        let json = built.page_info.settings.as_deref().ok_or(CoreError::VerifyFailed)?;
        let (reference, group) = page_info_read::layer_with_settings(&out, json).map_err(v)?;
        let info = req.page_info.as_ref().ok_or(CoreError::VerifyFailed)?;
        if !info.verify_settings(&group).map_err(v)? {
            return Err(CoreError::VerifyFailed);
        }
        Some(reference)
    } else {
        None
    };
    let mut untyped = 0usize;
    for (i, pr) in req.pages.iter().enumerate() {
        if let Some(batch) = control.batch.as_mut() {
            check_estimate(Some(batch.cancelled))?;
            if i == 0 {
                (batch.verifying)(0, req.pages.len());
                check_estimate(Some(batch.cancelled))?;
            }
        }
        let src = &ws.sources[pr.source as usize];
        if !out.load_pdf_page(i as i32).map(|p| is_page(&p.object())).map_err(v)? {
            untyped += 1;
        }
        let want_size = rotated(src.sizes[pr.page as usize], pr.rotation);
        let b = out.load_page(i as i32).and_then(|p| p.bounds()).map_err(v)?;
        let got_size = SizePt { width: b.x1 - b.x0, height: b.y1 - b.y0 };
        let rot = out.load_pdf_page(i as i32).and_then(|p| p.rotation()).map_err(v)?;
        let text_output = clean.as_ref().unwrap_or(&out);
        if req.page_info.as_deref().is_some_and(page_info_write::PageInfoOutput::foreign)
            && page_info_read::has_foreign(&out, &out.find_page(i as i32).map_err(v)?).map_err(v)?
        {
            return Err(CoreError::VerifyFailed);
        }
        if let Some(expected) = built.page_info.pages.get(i) {
            let page = out.find_page(i as i32).map_err(v)?;
            if let Some(layer) = layer {
                if out.filter_watermark_blocks(&page, layer, false).map_err(v)? != expected.blocks {
                    return Err(CoreError::VerifyFailed);
                }
            }
            if let Some(text) = &expected.rendered_text {
                if !same_text(text, &page_text_without_annots(&out, i as i32)?, true) {
                    return Err(CoreError::VerifyFailed);
                }
            }
            if !expected.forms.is_empty() {
                let page = text_output.find_page(i as i32).map_err(v)?;
                if !page_info_write::verify_forms(text_output, &page, expected).map_err(v)? {
                    return Err(CoreError::VerifyFailed);
                }
            }
        }
        let source_text = |without_annots| {
            if let Some((all, content)) = built.cleaned_text.get(&i) {
                Ok(if without_annots { content.clone() } else { all.clone() })
            } else if without_annots {
                page_text_without_annots(&src.doc.inner, pr.page as i32)
            } else {
                page_text(&src.doc.inner, pr.page as i32)
            }
        };
        // Eklemeli sayfada açıklama metni dışarıda bırakılarak karşılaştırılır (eklenen açıklamalar metni değiştirmesin).
        let marked = built.marks[i].as_ref();
        let baked: Vec<_> = req.marks.as_ref().and_then(|m| m.get(&(pr.source, pr.page))).into_iter().flat_map(|marks| marks.iter())
            .filter_map(|p| match &p.mark {
                Mark::TextBox { text, rect, bake: true, .. } => Some((expected_baked_text(text), *rect)),
                _ => None,
            }).collect();
        let text_ok = if !baked.is_empty() {
            check_baked_text(text_output, i, got_size, built.rotations[i], &baked)?;
            let source = source_text(true)?;
            let mut want = source.clone();
            for (text, _) in &baked {
                want.push_str(text);
            }
            let got = page_text_without_annots(text_output, i as i32)?;
            if req.flatten {
                words_contained(&source, &got) && contains_chars(&want, &got)
            } else {
                same_text(&want, &got, true)
            }
        } else if req.flatten {
            // Basılan değerler metni artırır, eksiltmez: kaynağın (açıklamasız) sözcükleri çıktıda bulunmalı.
            words_contained(&source_text(true)?, &page_text(text_output, i as i32)?)
        } else {
            let annotated = marked.is_some() || built.fields.pages.get(i).copied().unwrap_or(false);
            let (want_text, got_text) = if annotated {
                (source_text(true)?, page_text_without_annots(text_output, i as i32)?)
            } else {
                (source_text(false)?, page_text(text_output, i as i32)?)
            };
            same_text(&want_text, &got_text, pr.rotation != 0)
        };
        if !close(want_size, got_size) || rot != built.rotations[i] || !text_ok {
            return Err(CoreError::VerifyFailed);
        }
        crate::fields_write::verify_visible(&out, i, &built.fields, built.rotations[i]).map_err(|_| CoreError::FormVerifyFailed)?;
        if let Some(want) = marked {
            let page = out.find_page(i as i32).map_err(|_| CoreError::MarksVerifyFailed)?;
            // Sabitlenmiş dosyada eklemeler sayfaya basılıdır: açıklama sayısı yerine yalnız görseller denetlenir (kalanlar `verify_flattened`'da).
            let annots_ok = req.flatten || supported_annots(&page).is_ok_and(|a| a.len() == want.annots);
            // Görsel denetimi adın bir görsele çözüldüğünü kanıtlar, sayfanın onu çizdiğini değil.
            if !annots_ok || !want.images.iter().all(|name| is_page_image(&page, name)) {
                return Err(CoreError::MarksVerifyFailed);
            }
            if let Some(states) = built.retained_annots.get(i).and_then(Option::as_ref).filter(|_| !req.flatten) {
                let actual = annots(&page).and_then(|items| items.iter().map(annot_state).collect::<Result<Vec<_>, _>>());
                let output_doc = Document { inner: mupdf::Document::clone(&out), pages: req.pages.len() as u32 };
                let links = output_doc.links(i as u32).map_err(|_| CoreError::MarksVerifyFailed)?;
                if actual.as_ref().ok() != Some(&states.items) || links != states.links {
                    return Err(CoreError::MarksVerifyFailed);
                }
            }
        }
        if let Some(batch) = control.batch.as_mut() {
            (batch.verifying)(i + 1, req.pages.len());
        }
    }
    if has_bake && !req.flatten {
        if let Some(clean) = &clean {
            crate::redact_verify::check_areas(req, clean, &built.rotations)?;
        }
    }
    if req.flatten {
        crate::fields_write::verify_flattened(&out, req.pages.len()).map_err(|_| CoreError::FormVerifyFailed)?;
    } else if !built.fields.expected.is_empty() {
        crate::fields_write::verify_values(&out, &built.fields)?;
    }
    // Yedek denetim: sayfa ağacından çıkarılan bir sayfa başka bir başvuru yüzünden dosyada kaldıysa
    // `/Type /Page` nesnesi sayısı ağaçtaki sayfaları ve özgün dosyadaki ağaç dışı sayfaları aşar;
    // silinen içerik sızmasın diye yazım reddedilir. Özgün dosyanın kendi yetim sayfaları (bayat etiket
    // ağacı, adlandırılmış hedef) yazımı engellemez.
    if let Some(orphans) = built.baseline_orphans {
        if count_page_objects(&out).map_err(v)? > req.pages.len() - untyped + orphans {
            return Err(CoreError::VerifyFailed);
        }
    }
    if req.redactions.is_some() || !off_page.is_empty() {
        let areas_checked = has_bake || req.flatten;
        #[cfg(test)]
        let (areas_checked, clean) = if let Some(edit) = _hooks.before_redact_verify {
            // Genel metin karşılaştırması önce çalıştığı için geçici dosya burada değiştirilir.
            drop(out);
            drop(clean);
            edit(tmp);
            out = PdfDocument::open(utf8).map_err(|_| CoreError::VerifyFailed)?;
            security.verify(&mut out)?;
            (areas_checked && req.flatten, None)
        } else { (areas_checked, clean) };
        crate::redact_verify::check(ws, req, tmp, &out, clean.as_ref(), &built.rotations, off_page, areas_checked)?;
    }
    Ok(policy)
}

/// Windows'ta MuPDF açık dosyanın üzerine yer değiştirmeyi engeller; bırakılan belgenin yerine boş bir belge konur.
pub(crate) fn placeholder() -> Document {
    let empty = PdfDocument::new();
    Document { inner: mupdf::Document::clone(&empty), pages: 0 }
}

fn is_unsupported(e: &std::io::Error) -> bool {
    // ERROR_INVALID_FUNCTION (1) ve ERROR_NOT_SUPPORTED (50): dosya sistemi sabit bağı bilmiyor (FAT/exFAT).
    e.kind() == std::io::ErrorKind::Unsupported || matches!(e.raw_os_error(), Some(1 | 50))
}

/// Geçici dosyayı hedef adına koyar. Dönüş `true`: geçici dosya yeniden adlandırıldı (silinecek bir şey kalmadı);
/// `false`: sabit bağ kuruldu, geçici ad hâlâ duruyor ve silinmeli.
/// Değiştirmeye izin yoksa `hard_link` hedef varsa başarısız olur; bakma ile koyma arasındaki yarış kapanır.
fn place(tmp: &Path, target: &Path, allow_replace: bool, hooks: &Hooks) -> Result<bool, CoreError> {
    if hooks.fail_rename {
        return Err(CoreError::Locked);
    }
    let rename = || std::fs::rename(tmp, target).map(|_| true).map_err(|e| rename_err(&e, target));
    if allow_replace {
        return rename();
    }
    match std::fs::hard_link(tmp, target) {
        Ok(()) => Ok(false),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(CoreError::TargetExists),
        Err(e) if is_unsupported(&e) => {
            // shortcut: sabit bağ olmayan dosya sistemlerinde bakma + yeniden adlandırma arasında dar bir yarış kalır.
            if target.exists() {
                Err(CoreError::TargetExists)
            } else {
                rename()
            }
        }
        Err(e) => Err(rename_err(&e, target)),
    }
}

pub(crate) fn write(ws: &mut Workspace, mut req: WriteRequest, hooks: &Hooks) -> Result<WriteReport, CoreError> {
    let target_stamp = ws.original_write_stamp(&req.target)?;
    if target_stamp.is_some() {
        req.target = ws.path().to_owned();
    }
    let placed = write_releasing(ws, req, hooks, None, &[], target_stamp)?;
    if matches!(placed.reopened, Some(false)) {
        return Err(CoreError::SavedReopenFailed);
    }
    if placed.reopened == Some(true) {
        ws.encryption_policy = placed.policy;
    }
    Ok(placed.report)
}

pub(crate) struct Placement {
    bytes: u64,
    pub report: WriteReport,
    pub policy: EncryptionPolicy,
    pub stamp: Option<Stamp>,
    pub reopened: Option<bool>,
}

/// `release`: hedefle aynı dosyayı tutan, yalnız geçmişte duran kaynak (Windows'ta yer değiştirmeyi engeller) ve yerine geçecek bellek kopyası
/// (yoksa yer tutucu). Geçici çıktı doğrulamadan geçmeden bırakılmaz: doğrulama reddederse kaynak, yedek bütçesi ve geçmiş olduğu gibi kalır.
pub(crate) fn write_releasing(ws: &mut Workspace, req: WriteRequest, hooks: &Hooks, release: Option<(usize, Option<Source>)>, off_page: &[crate::drafts::Applied], target_stamp: Option<Stamp>) -> Result<Placement, CoreError> {
    write_impl(ws, req, WriteControl { hooks, batch: None }, release, off_page, target_stamp)
        .map(|placed| placed.expect("ordinary save always publishes"))
}

pub(crate) struct BatchWrite<'a> {
    pub before: u64,
    pub cancelled: &'a AtomicBool,
    /// Kaynağın diskteki damgası karşılaştırılır (bellekteki OCR kopyasında anlamsız: `false`).
    pub check_source: bool,
    pub verifying: &'a mut dyn FnMut(usize, usize),
}

struct WriteControl<'a, 'b> {
    hooks: &'a Hooks,
    batch: Option<&'a mut BatchWrite<'b>>,
}

pub(crate) fn write_compressed_copy(ws: &mut Workspace, req: WriteRequest, batch: &mut BatchWrite<'_>) -> Result<Option<u64>, CoreError> {
    let placed = write_impl(ws, req, WriteControl { hooks: &Hooks::default(), batch: Some(batch) }, None, &[], None)?;
    Ok(placed.map(|placement| placement.bytes))
}

fn write_impl(ws: &mut Workspace, mut req: WriteRequest, mut control: WriteControl<'_, '_>, release: Option<(usize, Option<Source>)>, off_page: &[crate::drafts::Applied], target_stamp: Option<Stamp>) -> Result<Option<Placement>, CoreError> {
    let hooks = control.hooks;
    let cancelled = control.batch.as_ref().map(|batch| batch.cancelled);
    let before = control.batch.as_ref().map(|batch| batch.before);
    let check_source = control.batch.as_ref().is_some_and(|batch| batch.check_source);
    check_estimate(cancelled)?;
    req.options.validate()?;
    validate(ws, &req)?;
    let extra = req.redactions.take().filter(|records| !records.is_empty());
    req.redactions = match (ws.pending_redactions(&req.pages), extra) {
        (Some(mut required), Some(extra)) => {
            let pages: HashSet<_> = required.iter().map(|a| a.page).collect();
            std::sync::Arc::make_mut(&mut required).extend(extra.iter().filter(|a| !pages.contains(&a.page)).cloned());
            Some(required)
        }
        (required, extra) => required.or(extra),
    };
    if !req.clean_metadata && !off_page.is_empty() {
        let base = ws.base_source(&req.pages);
        // Taban belge bilgisini, aktarılan sayfalar da kaynaklarındaki XMP'yi taşıyabilir.
        let sources: HashSet<_> = req.pages.iter().map(|p| p.source).collect();
        req.clean_metadata = off_page.iter().any(|a| sources.contains(&a.page.0) || ws.same_metadata_source(base, a.page.0));
    }
    if ws.sources.iter().any(|s| s.bytes.is_none() && stamp_of(&s.path) != s.stamp) {
        return Err(CoreError::SourceChanged);
    }
    let target_source = ws.sources.iter().find(|s| {
        req.allow_replace && s.bytes.is_none() && (s.path == req.target || same_file(&s.path, &req.target))
    });
    match std::fs::metadata(&req.target) {
        Ok(_) if before.is_some() => return Err(CoreError::TargetExists),
        Ok(m) if m.is_dir() => return Err(internal("target is a directory")),
        Ok(_) if !req.allow_replace => return Err(CoreError::TargetExists),
        Ok(m) if m.permissions().readonly() => return Err(CoreError::ReadOnly),
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(io_err(&e)),
    }

    let source = &ws.sources[base_source(ws, &req)];
    let batch_source_changed = || check_source && stamp_of(ws.path()) != source.stamp;
    let explicit_security = req.options.security.is_some();
    let security = OutputSecurity::new(req.options.security.take(), req.keep_encryption, &ws.encryption_policy, source.encryption.as_ref())?;
    let verify_redactions = req.redactions.is_some() || !off_page.is_empty();
    let prepare_trial = |compress, verify_output| {
        let built = build(ws, &req, hooks, !off_page.is_empty(), verify_output, cancelled)?;
        encode(built, &req, source, &security, verify_redactions, compress, cancelled)
    };
    let write_trial = |compress| {
        let (base, options, built) = prepare_trial(compress, true)?;
        // Hazırlıktaki denetim dosyaları kapanınca çıktı için yer ayır.
        let tmp = create_temp(&req.target)?;
        let size = save_pdf(&base, options, &tmp.path)?;
        #[cfg(test)]
        let size = if let Some(hook) = hooks.after_trial_save {
            hook(compress, &tmp.path)?;
            std::fs::metadata(&tmp.path).map_err(|e| io_err(&e))?.len()
        } else { size };
        check_estimate(cancelled)?;
        Ok::<_, CoreError>((tmp, built, size))
    };
    let (winner, warning) = if let Some(level) = req.options.compress {
        let limit = if let Some(before) = before {
            before
        } else {
            let (base, options, _) = prepare_trial(None, false)?;
            base.measure_write(options).map_err(pdf_err)?.0
        };
        let compressed = (|| {
            let light = write_trial(Some(CompressLevel::Light))?;
            if level != CompressLevel::Light {
                let rewritten = write_trial(Some(level))?;
                if rewritten.2 < light.2 && rewritten.2 < limit {
                    return Ok(rewritten);
                }
            }
            Ok(light)
        })();
        match compressed {
            Ok(trial) if trial.2 < limit => (Some(trial), None),
            Ok(_) if before.is_some() => {
                return if batch_source_changed() { Err(CoreError::SourceChanged) } else { Ok(None) };
            }
            Ok(trial) => ((trial.2 == limit).then_some(trial), Some(WriteWarning::CompressionNoGain)),
            Err(CoreError::Cancelled) => return Err(CoreError::Cancelled),
            Err(error) if before.is_some() => return Err(error),
            Err(_) => (None, Some(WriteWarning::CompressionFailed)),
        }
    } else {
        (None, None)
    };
    let (mut tmp, mut built, bytes) = winner.map_or_else(|| write_trial(None), Ok)?;
    if let Some(warning) = warning {
        built.warnings.push(warning);
    }
    if explicit_security {
        built.warnings.retain(|warning| *warning != WriteWarning::EncryptionRemoved);
    }
    #[cfg(test)]
    if hooks.fail_after_temp {
        return Err(internal("injected failure"));
    }
    let policy = verify(ws, &req, &tmp.path, &built, &security, &mut control, off_page)?;
    check_estimate(cancelled)?;
    // Yeniden adlandırmadan önce içerik diske inmeli; yoksa çökme sonrası hedef boş kalabilir. Kaynak bundan önce bırakılmaz.
    #[cfg(test)]
    if hooks.fail_sync {
        return Err(CoreError::DiskFull);
    }
    std::fs::OpenOptions::new().write(true).open(&tmp.path).and_then(|f| f.sync_all()).map_err(|e| io_err(&e))?;
    // Yeniden açma başarısızsa damga, araya girebilecek başka bir yazıma değil kendi çıktımıza ait olmalı.
    let saved_stamp = stamp_of(&tmp.path);
    #[cfg(test)]
    if let Some(h) = hooks.before_swap {
        h(&req.target);
    }
    // Kaynak bırakılmadan denetlenir ki dış değişiklikte çalışma alanı yer tutucuda kalmasın.
    if target_source.is_some_and(|s| stamp_of(&req.target) != s.stamp)
        || target_stamp.is_some_and(|expected| stamp_of(&req.target) != Some(expected))
        || batch_source_changed()
    {
        return Err(CoreError::SourceChanged);
    }
    check_estimate(cancelled)?;
    // Dosya tutamağı yalnız yer değiştirme için bırakılır; bellek kopyası ancak yer değiştirme başarılı olunca kaynağın yerine geçer.
    let released = release.map(|(i, replacement)| {
        ws.sources[i].doc = placeholder();
        ws.sources[i].bytes = Some(std::sync::Arc::new(Vec::new()));
        (i, replacement)
    });
    // Bellek kaynağı dosya tutmaz: yer değiştirmek için bırakılacak ya da sonradan yeniden açılacak bir şey yok.
    let over_source0 = ws.sources[ws.primary].bytes.is_none() && same_file(&req.target, &ws.sources[ws.primary].path);
    if over_source0 {
        drop(std::mem::replace(&mut ws.sources[ws.primary].doc, placeholder()));
    }
    let placed = if before.is_some() {
        crate::convert::rename_new(&tmp.path, &req.target, cancelled).map_err(|error| {
            if error.kind() == std::io::ErrorKind::Interrupted {
                CoreError::Cancelled
            } else if error.kind() == std::io::ErrorKind::AlreadyExists
                || (error.kind() == std::io::ErrorKind::PermissionDenied && req.target.symlink_metadata().is_ok())
            {
                CoreError::TargetExists
            } else {
                rename_err(&error, &req.target)
            }
        })
    } else {
        place(&tmp.path, &req.target, req.allow_replace, hooks)
    };
    if matches!(placed, Ok(true)) {
        tmp.disarm();
    }
    if let Some((i, replacement)) = released {
        if placed.is_ok() {
            if let Some(memory) = replacement {
                ws.sources[i] = memory;
            }
        } else {
            // Yer değiştirme başarısız: bırakılan özgün kaynak diskten geri açılır; açılamazsa hazır bellek kopyası kaynağın yerine geçer
            // (bütçe büyür); o da yoksa çağıran geçmişi temizler.
            let src = &ws.sources[i];
            let lineage = src.lineage;
            #[cfg(test)]
            if let Some(h) = hooks.before_restore {
                h(&src.path);
            }
            match open_source(src.path.clone(), src.password.as_ref().map(crate::workspace::Secret::dup)) {
                Ok(mut fresh) => {
                    fresh.lineage = lineage;
                    ws.sources[i] = fresh;
                }
                Err(_) => {
                    if let Some(memory) = replacement {
                        ws.sources[i] = memory;
                    }
                }
            }
        }
    }
    let reopened = over_source0.then(|| reopen_source0(ws, placed.is_ok(), &req.pages, &policy, hooks).is_ok());
    placed.map(|_| Some(Placement { report: WriteReport { warnings: built.warnings }, policy, stamp: saved_stamp, reopened, bytes }))
}

/// Hedef kaynak 0'ın dosyasıydı: dosyayı yeniden açar (3 deneme, kısa bekleyişle; antivirüs/dizinleyici dosyayı
/// kısa süre tutabilir). Yazım başarılıysa çalışma alanı yeni dosyaya geçer (liste özdeşlik, geçmiş boş); değilse
/// özgün dosya yeniden açılır. Açılamazsa liste, boyutlar ve geçmişe dokunulmaz.
fn reopen_source0(ws: &mut Workspace, replaced: bool, pages: &[PageRef], policy: &EncryptionPolicy, _hooks: &Hooks) -> Result<(), ()> {
    for attempt in 0..3u64 {
        if attempt > 0 {
            std::thread::sleep(std::time::Duration::from_millis(50 * attempt));
        }
        #[cfg(test)]
        if replaced && _hooks.fail_reopen {
            continue;
        }
        let pi = ws.primary;
        let path = ws.sources[pi].path.clone();
        let password = if replaced { policy.password.clone() } else { ws.sources[pi].password.clone() };
        let Ok(mut fresh) = open_source(path, password) else { continue };
        fresh.lineage = true;
        if replaced {
            ws.carry_read_text(pages, fresh.uid);
            ws.replace_written_pages(pages, pi as u32, fresh.doc.page_count());
            ws.signed = has_signed_signature(&fresh);
            ws.history.clear();
            ws.sources[pi] = fresh;
        } else {
            ws.sources[pi].doc = fresh.doc;
            ws.sources[pi].uid = fresh.uid;
        }
        return Ok(());
    }
    Err(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::PageRef;

    #[test]
    fn estimate_trial_does_not_buffer_or_reparse_output() {
        let trial = include_str!("produce.rs").split_once("\nfn estimate_trial(").unwrap().1
            .split_once("\nconst ESTIMATE_SAMPLE").unwrap().0;
        assert!(trial.contains(".measure_write("));
        assert!(!trial.contains("Vec::new") && !trial.contains("from_bytes") && !trial.contains("write_to_with_options"));
    }

    #[test]
    fn estimate_counting_writer_matches_serialized_output() {
        let input = fixture("redact_scan_ocr.pdf");
        let options = final_options(false, false);
        let document = || PdfDocument::open(input.to_str().unwrap()).unwrap();
        let (measured, images, image_bytes) = document().measure_write(options).unwrap();
        let mut output = Vec::new();
        document().write_to_with_options(&mut output, options).unwrap();
        assert_eq!(measured, output.len() as u64);
        let parsed = PdfDocument::from_bytes(&output).unwrap();
        let sizes: Vec<_> = (1..parsed.xref_len().unwrap() as i32)
            .map(|number| parsed.new_indirect(number, 0).unwrap())
            .filter(|object| object.is_stream().unwrap() && subtype_is(object, &[b"Image"]).unwrap())
            .map(|image| image.get_dict("Length").unwrap().unwrap().as_int().unwrap() as u64)
            .collect();
        assert!(!sizes.is_empty());
        assert_eq!(images, sizes.len());
        assert_eq!(image_bytes, sizes.into_iter().sum::<u64>());
    }

    #[test]
    fn estimate_documents_share_input_storage() {
        let bytes = std::sync::Arc::new(std::fs::read(fixture("report.pdf")).unwrap());
        let snapshot = Document::open_shared(bytes.clone(), None).unwrap();
        let fresh = PdfDocument::from_shared_bytes(bytes.clone()).unwrap();
        assert_eq!(std::sync::Arc::strong_count(&bytes), 3);
        assert_eq!(fresh.page_count().unwrap() as u32, snapshot.page_count());
        drop((snapshot, fresh));
        assert_eq!(std::sync::Arc::strong_count(&bytes), 1);
    }

    #[test]
    fn failed_light_saves_verified_plain_trial() {
        failed_compression_saves_verified_plain_trial(CompressLevel::Light, "light-fallback");
    }

    #[test]
    fn failed_rewrite_saves_verified_plain_trial() {
        failed_compression_saves_verified_plain_trial(CompressLevel::Balanced, "rewrite-fallback");
    }

    fn failed_compression_saves_verified_plain_trial(level: CompressLevel, tag: &str) {
        let (dir, path) = setup(tag);
        let mut ws = Workspace::open(path.clone(), None).unwrap();
        let pages = ws.info().page_count;
        let options = SaveOptions { compress: Some(level), security: None };
        let hooks = Hooks { after_trial_save: Some(match level {
            CompressLevel::Light => |compress, _| if compress.is_some() { Err(CoreError::DiskFull) } else { Ok(()) },
            _ => |compress, _| if compress == Some(CompressLevel::Balanced) { Err(CoreError::DiskFull) } else { Ok(()) },
        }), ..Default::default() };
        let outcome = ws.save(crate::SaveTarget::Overwrite, u64::MAX, &hooks, false, options).unwrap();
        let crate::SaveOutcome::Reopened(out) = outcome else { panic!("expected reopened plain trial") };
        assert!(out.warnings.contains(&WriteWarning::CompressionFailed));
        assert!(!out.warnings.contains(&WriteWarning::CompressionNoGain));
        assert_eq!(Document::open(&path, None).unwrap().page_count(), pages);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        drop(ws);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn balanced_winning_trial_never_writes_plain_file() {
        let (dir, path) = setup("balanced-trials");
        std::fs::copy(fixture("redact_scan_ocr.pdf"), &path).unwrap();
        let mut ws = Workspace::open(path.clone(), None).unwrap();
        let options = SaveOptions { compress: Some(CompressLevel::Balanced), security: None };
        let hooks = Hooks { after_trial_save: Some(|compress, path| {
            let temporary = std::fs::read_dir(path.parent().unwrap()).unwrap()
                .filter(|entry| entry.as_ref().unwrap().path().extension().is_some_and(|ext| ext == "tmp"))
                .count();
            match compress {
                Some(CompressLevel::Light) => assert_eq!(temporary, 1),
                Some(CompressLevel::Balanced) => assert_eq!(temporary, 2),
                _ => panic!("unexpected disk trial: {compress:?}"),
            }
            Ok(())
        }), ..Default::default() };
        let crate::SaveOutcome::Reopened(out) = ws.save(crate::SaveTarget::Overwrite, u64::MAX, &hooks, false, options).unwrap()
            else { panic!("expected reopened compressed trial") };
        assert!(!out.warnings.contains(&WriteWarning::CompressionNoGain));
        drop(ws);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn larger_rewrite_publishes_smaller_light_trial() {
        use std::io::Write;

        let (dir, path) = setup("larger-rewrite");
        {
            let mut pdf = PdfDocument::open(fixture("small.pdf").to_str().unwrap()).unwrap();
            let mut pixmap = mupdf::Pixmap::new_with_w_h(&mupdf::Colorspace::device_gray(), 32, 32, false).unwrap();
            for (index, sample) in pixmap.samples_mut().iter_mut().enumerate() {
                *sample = index as u8;
            }
            let thumb = pdf.add_image(&mupdf::Image::from_pixmap(&pixmap).unwrap()).unwrap();
            pdf.find_page(0).unwrap().dict_put("Thumb", thumb).unwrap();
            pdf.save(path.to_str().unwrap()).unwrap();
        }
        let save_as = |name, compress, hooks: &Hooks| {
            let target = dir.join(name);
            let mut ws = Workspace::open(path.clone(), None).unwrap();
            let options = SaveOptions { compress, security: None };
            let outcome = ws.save(crate::SaveTarget::As(target.clone()), u64::MAX, hooks, false, options).unwrap();
            (target, outcome)
        };
        let (plain, _) = save_as("plain.pdf", None, &Hooks::default());
        let (light, _) = save_as("light.pdf", Some(CompressLevel::Light), &Hooks::default());
        let hooks = Hooks { after_trial_save: Some(|compress, path| {
            if compress == Some(CompressLevel::Balanced) {
                let mut file = std::fs::OpenOptions::new().append(true).open(path).unwrap();
                file.write_all(&[b' '; 4096]).unwrap();
                let light = path.with_file_name("light.pdf");
                assert!(file.metadata().unwrap().len() > std::fs::metadata(light).unwrap().len());
            }
            Ok(())
        }), ..Default::default() };
        let (balanced, outcome) = save_as("balanced.pdf", Some(CompressLevel::Balanced), &hooks);
        let size = |path| std::fs::metadata(path).unwrap().len();
        assert!(size(plain) > size(light.clone()));
        // MuPDF her yazımda /ID kimliğinin ikinci yarısını rastgele seçer; onaltılı/düz kodlama uzunluğu birkaç bayt değiştirir.
        assert!(size(balanced).abs_diff(size(light)) <= 64);
        let crate::SaveOutcome::Reopened(out) = outcome else { panic!("expected reopened Light trial") };
        assert!(out.warnings.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn cancelled_compression_does_not_publish_plain_trial() {
        let (dir, path) = setup("cancelled-compression");
        let original = std::fs::read(&path).unwrap();
        let mut ws = Workspace::open(path.clone(), None).unwrap();
        for level in [CompressLevel::Light, CompressLevel::Balanced] {
            let options = SaveOptions { compress: Some(level), security: None };
            let hooks = Hooks { after_trial_save: Some(match level {
                CompressLevel::Light => |compress, _| if compress == Some(CompressLevel::Light) { Err(CoreError::Cancelled) } else { Ok(()) },
                _ => |compress, _| if compress == Some(CompressLevel::Balanced) { Err(CoreError::Cancelled) } else { Ok(()) },
            }), ..Default::default() };
            assert!(matches!(ws.save(crate::SaveTarget::Overwrite, u64::MAX, &hooks, false, options), Err(CoreError::Cancelled)));
            assert_eq!(std::fs::read(&path).unwrap(), original);
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        }
        drop(ws);
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn setup(tag: &str) -> (PathBuf, PathBuf) {
        let d = std::env::temp_dir().join(format!("app-1c1-hook-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let t = d.join("hedef.pdf");
        std::fs::copy(fixture("small.pdf"), &t).unwrap();
        (d, t)
    }

    fn fixture(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures").join(name)
    }

    fn run(hooks: Hooks, tag: &str) {
        let (d, target) = setup(tag);
        let before = std::fs::read(&target).unwrap();
        let mut ws = Workspace::open(fixture("report.pdf"), None).unwrap();
        let req = WriteRequest {
            merge: false,
            options: Default::default(),
            pages: vec![PageRef { source: 0, page: 0, rotation: 0 }],
            target: target.clone(),
            keep_encryption: true,
            outline: OutlinePolicy::Remap,
            allow_replace: true,
            marks: None,
            fields: None,
            flatten: false,
            redactions: None,
            clean_metadata: false,
            page_info: None,
        };
        let err = write(&mut ws, req, &hooks).unwrap_err();
        assert_eq!(err, if hooks.force_verify_fail { CoreError::VerifyFailed } else { internal("injected failure") });
        assert_eq!(std::fs::read(&target).unwrap(), before);
        let tmps = std::fs::read_dir(&d).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().ends_with(".tmp")).count();
        assert_eq!(tmps, 0);
        drop(ws);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn write_failure_keeps_target_intact() {
        run(Hooks { fail_after_temp: true, ..Default::default() }, "fail");
    }

    #[test]
    fn verify_failure_keeps_target_intact() {
        run(Hooks { force_verify_fail: true, ..Default::default() }, "verify");
    }

    #[test]
    fn verify_compares_text_on_marked_pages() {
        let d = std::env::temp_dir().join(format!("app-verify-marked-text-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let out = d.join("out.pdf");
        let mut ws = Workspace::open(fixture("report.pdf"), None).unwrap();
        write(&mut ws, req(vec![pr(0), pr(1)], &out, true), &Hooks::default()).unwrap();
        // Çıktı 0,1 sırasında; istek ise 1,0 bekliyor: sayfa metinleri farklı olduğundan reddedilmeli.
        let swapped = req(vec![pr(1), pr(0)], &out, true);
        for marks in [vec![None, None], vec![Some(Expected { annots: 0, images: Vec::new() }); 2]] {
            let built = Built { rotations: vec![0, 0], warnings: vec![], baseline_orphans: None, marks, retained_annots: vec![], fields: Default::default(), page_info: Default::default(), cleaned_text: HashMap::new() };
        let mut control = WriteControl { hooks: &Hooks::default(), batch: None };
        assert_eq!(verify(&ws, &swapped, &out, &built, &OutputSecurity::Plain, &mut control, &[]).err(), Some(CoreError::VerifyFailed));
        }
        drop(ws);
        std::fs::remove_dir_all(&d).unwrap();
    }

    fn req(pages: Vec<PageRef>, target: &Path, allow_replace: bool) -> WriteRequest {
        WriteRequest { merge: false, options: Default::default(), pages, target: target.to_path_buf(), keep_encryption: true, outline: OutlinePolicy::Remap, allow_replace, marks: None, fields: None, flatten: false, redactions: None, clean_metadata: false, page_info: None }
    }
    fn pr(page: u32) -> PageRef {
        PageRef { source: 0, page, rotation: 0 }
    }

    /// Hedef kaynak 0'ın dosyası; yeniden açma başarısız olursa liste ve boyutlara dokunulmaz.
    #[test]
    fn reopen_failure_after_save_reports_and_keeps_state() {
        let d = std::env::temp_dir().join(format!("app-1c1-hook-reopen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let t = d.join("belge.pdf");
        std::fs::copy(fixture("outline.pdf"), &t).unwrap();
        let mut ws = Workspace::open(t.clone(), None).unwrap();
        let before_info = ws.info();
        let hooks = Hooks { fail_reopen: true, ..Default::default() };
        let err = write(&mut ws, req(vec![pr(1), pr(0)], &t, true), &hooks).unwrap_err();
        assert_eq!(err, CoreError::SavedReopenFailed);
        // Dosya yazıldı (2 sayfa); çalışma alanı tutarlı (eski liste/boyutlar), çökme yok.
        assert_eq!(mupdf::Document::open(t.to_str().unwrap()).unwrap().page_count().unwrap(), 2);
        assert_eq!(ws.list().len(), before_info.page_count as usize);
        assert_eq!(ws.info().pages.len(), before_info.pages.len());
        drop(ws);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Yer değiştirme başarısız ve yeniden açma da başarısız: hata özgün hata, çalışma alanı bozulmaz.
    #[test]
    fn rename_failure_with_reopen_failure_keeps_workspace() {
        let d = std::env::temp_dir().join(format!("app-1c1-hook-renamefail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let t = d.join("belge.pdf");
        std::fs::copy(fixture("outline.pdf"), &t).unwrap();
        let before = std::fs::read(&t).unwrap();
        let mut ws = Workspace::open(t.clone(), None).unwrap();
        let n = ws.list().len();
        let hooks = Hooks { fail_rename: true, fail_reopen: true, ..Default::default() };
        assert_eq!(write(&mut ws, req(vec![pr(0)], &t, true), &hooks).unwrap_err(), CoreError::Locked);
        assert_eq!(std::fs::read(&t).unwrap(), before);
        assert_eq!(ws.list().len(), n);
        assert_eq!(ws.info().pages.len(), n);
        let tmps = std::fs::read_dir(&d).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().ends_with(".tmp")).count();
        assert_eq!(tmps, 0);
        drop(ws);
        std::fs::remove_dir_all(&d).unwrap();
    }

    fn create_target(p: &Path) {
        std::fs::write(p, b"baska").unwrap();
    }

    #[test]
    fn source_changed_during_overwrite_keeps_target_and_workspace() {
        use std::io::Write;

        fn append_external(p: &Path) {
            std::fs::OpenOptions::new().append(true).open(p).unwrap().write_all(b"\n%baska\n").unwrap();
        }

        let (d, t) = setup("changed-source");
        let mut expected = std::fs::read(&t).unwrap();
        expected.extend_from_slice(b"\n%baska\n");
        let mut ws = Workspace::open(t.clone(), None).unwrap();
        let hooks = Hooks { before_swap: Some(append_external), ..Default::default() };

        assert_eq!(write(&mut ws, req(vec![pr(0)], &t, true), &hooks), Err(CoreError::SourceChanged));
        assert_eq!(std::fs::read(&t).unwrap(), expected);
        assert_eq!(ws.sources[ws.primary].doc.page_count(), 2);
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
        drop(ws);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Derleme/doğrulama sırasında hedef oluşursa `allow_replace == false` üzerine yazmaz.
    #[test]
    fn target_created_during_write_is_not_overwritten() {
        let d = std::env::temp_dir().join(format!("app-1c1-hook-race-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let t = d.join("yeni.pdf");
        let mut ws = Workspace::open(fixture("small.pdf"), None).unwrap();
        let hooks = Hooks { before_swap: Some(create_target), ..Default::default() };
        assert_eq!(write(&mut ws, req(vec![pr(0)], &t, false), &hooks).unwrap_err(), CoreError::TargetExists);
        assert_eq!(std::fs::read(&t).unwrap(), b"baska");
        let tmps = std::fs::read_dir(&d).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().ends_with(".tmp")).count();
        assert_eq!(tmps, 0);
        drop(ws);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Hedef yokken sabit bağ yolu çalışır ve geçici dosya kalmaz.
    #[test]
    fn hard_link_path_places_file_and_removes_temp() {
        let d = std::env::temp_dir().join(format!("app-1c1-hook-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let t = d.join("yeni.pdf");
        let mut ws = Workspace::open(fixture("small.pdf"), None).unwrap();
        write(&mut ws, req(vec![pr(1)], &t, false), &Hooks::default()).unwrap();
        assert_eq!(mupdf::Document::open(t.to_str().unwrap()).unwrap().page_count().unwrap(), 1);
        let tmps = std::fs::read_dir(&d).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().ends_with(".tmp")).count();
        assert_eq!(tmps, 0);
        drop(ws);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// I1: dosya yazıldı ama yeniden açılamadı; yedek varsa kaynak yedekten kurulur, çizim/geri alma/Farklı kaydet sürer.
    #[test]
    fn save_reopen_failure_rebuilds_source_from_backup() {
        let d = std::env::temp_dir().join(format!("app-1c1-hook-savereopen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let t = d.join("belge.pdf");
        std::fs::copy(fixture("outline.pdf"), &t).unwrap();
        let mut ws = Workspace::open(t.clone(), None).unwrap();
        let n = ws.list().len();
        ws.apply(vec![pr(1)]).unwrap();
        let hooks = Hooks { fail_reopen: true, ..Default::default() };
        let outcome = ws.save(crate::workspace::SaveTarget::Overwrite, u64::MAX, &hooks, false, Default::default()).unwrap();
        assert!(matches!(outcome, crate::SaveOutcome::PlacedNotReopened(_)));
        assert!(ws.display_list(ws.list()[0], 1.0, false).is_ok());
        assert!(ws.undo().is_some());
        assert_eq!(ws.list().len(), n);
        assert!(ws.display_list(ws.list()[0], 1.0, false).is_ok());
        let out = d.join("yeni.pdf");
        let info = ws.save(crate::workspace::SaveTarget::As(out.clone()), u64::MAX, &Hooks::default(), false, Default::default()).unwrap().info.clone();
        assert_eq!(info.page_count as usize, n);
        assert_eq!(mupdf::Document::open(out.to_str().unwrap()).unwrap().page_count().unwrap() as usize, n);
        drop(ws);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn placed_not_reopened_reports_new_policy_and_can_reload() {
        let (dir, path) = setup("stale-encryption");
        std::fs::copy(fixture("forms_encrypted.pdf"), &path).unwrap();
        let mut ws = Workspace::open(path.clone(), Some("test123".into())).unwrap();
        let options = SaveOptions {
            compress: None,
            security: Some(crate::Security::Set {
                user_password: "yeni".into(), allow_print: false, allow_copy: true, allow_modify: false,
            }),
        };
        let hooks = Hooks { fail_reopen: true, ..Default::default() };
        let outcome = ws.save(crate::SaveTarget::Overwrite, u64::MAX, &hooks, false, options).unwrap();
        assert!(matches!(outcome, crate::SaveOutcome::PlacedNotReopened(_)));
        assert!(outcome.info.encrypted && outcome.info.user_password_required);
        assert!(!outcome.info.permissions.print);
        assert_eq!(ws.sources[ws.primary].password.as_ref().unwrap().as_str(), "test123");
        assert!(ws.reload().unwrap().permissions.copy);
        assert!(Document::open(&path, Some("yeni")).is_ok());
        assert_eq!(Document::open(&path, Some("test123")).err(), Some(CoreError::WrongPassword));
        drop(ws);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn save_as_unreopened_keeps_old_policy() {
        for (tag, security, new_password) in [
            ("remove", crate::Security::Remove, None),
            ("set", crate::Security::Set {
                user_password: "yeni".into(), allow_print: false, allow_copy: false, allow_modify: false,
            }, Some("yeni")),
        ] {
            let (dir, path) = setup(tag);
            let other = dir.join("other.pdf");
            std::fs::copy(fixture("forms_encrypted.pdf"), &path).unwrap();
            let mut ws = Workspace::open(path.clone(), Some("test123".into())).unwrap();
            let original = ws.info();
            let hooks = Hooks { fail_reopen: true, ..Default::default() };
            let options = SaveOptions { compress: None, security: Some(security) };
            let result = ws.save(crate::SaveTarget::As(other.clone()), u64::MAX, &hooks, false, options).unwrap();
            assert!(matches!(result, crate::SaveOutcome::PlacedNotReopened(_)));
            assert_eq!(ws.path(), path);
            assert_eq!(result.info.encrypted, original.encrypted);
            assert_eq!(result.info.user_password_required, original.user_password_required);
            assert_eq!(result.info.permissions, original.permissions);
            assert!(Document::open(&other, new_password).is_ok());
            ws.save(crate::SaveTarget::Overwrite, u64::MAX, &Hooks::default(), false, SaveOptions::default()).unwrap();
            assert_eq!(Document::open(&path, None).err(), Some(CoreError::NeedsPassword));
            assert!(Document::open(&path, Some("test123")).is_ok());
            drop(ws);
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn save_validates_password_before_touching_target() {
        let (dir, _) = setup("invalid-password-before-target");
        let mut ws = Workspace::open(fixture("small.pdf"), None).unwrap();
        for (password, expected) in [
            ("a\0b".to_owned(), CoreError::PasswordInvalid),
            ("ş".repeat(64), CoreError::PasswordTooLong),
        ] {
            let options = SaveOptions {
                compress: None,
                security: Some(crate::Security::Set {
                    user_password: password, allow_print: true, allow_copy: true, allow_modify: true,
                }),
            };
            assert_eq!(ws.save(crate::SaveTarget::As(dir.clone()), u64::MAX, &Hooks::default(), false, options).unwrap_err(), expected);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    static SCRATCH_NEEDS_PW: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
    fn probe_scratch(p: &Path) {
        let d = mupdf::Document::open(p.to_str().unwrap()).unwrap();
        SCRATCH_NEEDS_PW.store(d.needs_password().unwrap() as i32, Ordering::SeqCst);
    }

    /// I3: şifreli kaynakta silme yedek denetimi için yazılan geçici dosya şifreli kalır.
    #[test]
    fn encrypted_baseline_scratch_stays_encrypted() {
        let d = std::env::temp_dir().join(format!("app-1c1-hook-scratchenc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let t = d.join("cikti.pdf");
        let mut ws = Workspace::open(fixture("encrypted_outline.pdf"), Some("test123".into())).unwrap();
        let hooks = Hooks { scratch_written: Some(probe_scratch), ..Default::default() };
        write(&mut ws, req(vec![pr(0), pr(1)], &t, false), &hooks).unwrap();
        assert_eq!(SCRATCH_NEEDS_PW.load(Ordering::SeqCst), 1);
        let mut out = mupdf::pdf::PdfDocument::open(t.to_str().unwrap()).unwrap();
        assert!(out.needs_password().unwrap());
        assert!(out.authenticate("test123").unwrap());
        assert_eq!(out.page_count().unwrap(), 2);
        drop(out);
        drop(ws);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
