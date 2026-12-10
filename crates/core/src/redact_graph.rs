//! Sil'in PDF nesne grafiği işleri: erişilebilirlik değişmezi, sayfa kaynaklarının budanması, MuPDF'in süzmediği içeriğin
//! reddi ve silinen nesnelere giden başvuruların süpürülmesi. Hepsi hata durumunda kapalıdır: okunamayan nesne, aşılan derinlik
//! ya da doğrulanamayan durum hata sayılır, sessizce geçilmez.
use crate::error::CoreError;
use mupdf::pdf::{PdfDocument, PdfObject};
use std::collections::HashSet;

pub(crate) type R<T> = Result<T, mupdf::Error>;

/// Ağaçta yukarı/aşağı yürürken izin verilen en büyük derinlik; aşılırsa işlem başarısız olur.
pub(crate) const MAX_DEPTH: u8 = 64;

/// Üst sınır: bir tarama bu kadar nesneden fazlasını işlerse (döngü ya da dev belge) başarısız olur.
const MAX_STEPS: usize = 50_000_000;

pub(crate) fn depth_error() -> mupdf::Error {
    mupdf::Error::InvalidArgument("object tree too deep".into())
}

pub(crate) fn node(doc: &PdfDocument, x: i32) -> R<PdfObject> {
    doc.xref_object(x)?.ok_or_else(|| mupdf::Error::InvalidArgument("missing object".into()))
}

pub(crate) fn indirect_of(o: &PdfObject) -> R<Option<i32>> {
    Ok(if o.is_indirect()? { Some(o.as_indirect()?).filter(|&x| x > 0) } else { None })
}

pub(crate) fn name_is(o: &PdfObject, want: &[u8]) -> R<bool> {
    Ok(o.is_name()? && o.as_name()? == want)
}

pub(crate) fn parent_of(doc: &PdfDocument, x: i32) -> R<Option<i32>> {
    match node(doc, x)?.get_dict("Parent")? {
        Some(p) => indirect_of(&p),
        None => Ok(None),
    }
}

/// Başvuruyu çözer (doğrudan nesne kendisidir).
fn resolved(o: &PdfObject) -> R<PdfObject> {
    Ok(if o.is_indirect()? { o.resolve()?.unwrap_or_else(|| o.clone()) } else { o.clone() })
}

fn is_page_tree(o: &PdfObject) -> R<bool> {
    if !o.is_dict()? {
        return Ok(false);
    }
    Ok(match o.get_dict("Type")? {
        Some(t) => name_is(&t, b"Page")? || name_is(&t, b"Pages")?,
        None => false,
    })
}

/// Köklerden ulaşılan nesne numaraları. Sayfa ağacı düğümleri (`/Page`, `/Pages`; `/Parent`, `/P`, `/Dest` ile gelenler) sayılmaz ve
/// içine girilmez: bir sayfanın kendi içeriği ile belgenin geri kalanı karışmasın.
pub(crate) fn reach(roots: Vec<PdfObject>, skip: &[&[u8]]) -> R<HashSet<i32>> {
    let mut seen = HashSet::new();
    scan_graph(roots, skip, &mut seen, |_| Ok(false))?;
    Ok(seen)
}

fn scan_graph(
    roots: Vec<PdfObject>, skip: &[&[u8]], seen: &mut HashSet<i32>, mut stop: impl FnMut(&PdfObject) -> R<bool>,
) -> R<bool> {
    let mut stack = roots;
    let mut steps = 0usize;
    while let Some(o) = stack.pop() {
        steps += 1;
        if steps > MAX_STEPS {
            return Err(depth_error());
        }
        let target = match indirect_of(&o)? {
            Some(x) => {
                if seen.contains(&x) {
                    continue;
                }
                let target = resolved(&o)?;
                if is_page_tree(&target)? {
                    continue;
                }
                seen.insert(x);
                target
            }
            None => o,
        };
        if stop(&target)? {
            return Ok(true);
        }
        if target.is_array()? {
            for i in 0..target.len()? as i32 {
                if let Some(e) = target.get_array(i)? {
                    stack.push(e);
                }
            }
        } else if target.is_dict()? {
            for i in 0..target.dict_len()? as i32 {
                if !skip.is_empty() && target.get_dict_key(i)?.map(|k| k.as_name()).transpose()?.is_some_and(|k| skip.contains(&k.as_slice())) {
                    continue;
                }
                if let Some(v) = target.get_dict_val(i)? {
                    stack.push(v);
                }
            }
        }
    }
    Ok(false)
}

/// Sayfanın içeriğinin kökleri: `/Contents`, geçerli (miras alınan) `/Resources` ve `/Annots`.
pub(crate) fn page_roots(doc: &PdfDocument, index: i32) -> R<Vec<PdfObject>> {
    let page = doc.find_page(index)?;
    let mut roots = Vec::new();
    for key in ["Contents", "Annots"] {
        roots.extend(page.get_dict(key)?);
    }
    roots.extend(page.get_dict_inheritable("Resources")?);
    Ok(roots)
}

/// Sayfanın `/Annots` öğeleri (başvuru ya da doğrudan sözlük).
fn annots_of(doc: &PdfDocument, index: i32) -> R<Vec<PdfObject>> {
    let Some(annots) = doc.find_page(index)?.get_dict("Annots")? else { return Ok(Vec::new()) };
    let annots = resolved(&annots)?;
    (0..annots.len()? as i32).filter_map(|i| annots.get_array(i).transpose()).collect()
}

/// Açıklamanın görünüm akışları (`/AP` içindeki `/N`, `/D`, `/R`; durum sözlüğü altındakiler dahil), nesne numarasıyla.
fn ap_streams(doc: &PdfDocument, annot: &PdfObject) -> R<Vec<i32>> {
    let Some(ap) = annot.get_dict("AP")? else { return Ok(Vec::new()) };
    let ap = resolved(&ap)?;
    let mut out = Vec::new();
    for key in ["N", "D", "R"] {
        let Some(entry) = ap.get_dict(key)? else { continue };
        let mut candidates = vec![entry.clone()];
        if let Some(x) = indirect_of(&entry)? {
            if !doc.new_indirect(x, 0)?.is_stream()? {
                candidates = state_values(&resolved(&entry)?)?;
            }
        } else if entry.is_dict()? {
            candidates = state_values(&entry)?;
        }
        for c in candidates {
            if let Some(x) = indirect_of(&c)? {
                if doc.new_indirect(x, 0)?.is_stream()? {
                    out.push(x);
                }
            }
        }
    }
    Ok(out)
}

fn state_values(d: &PdfObject) -> R<Vec<PdfObject>> {
    (0..d.dict_len()? as i32).filter_map(|i| d.get_dict_val(i).transpose()).collect()
}

/// Silinen sayfaların özgün içeriğine ait nesneler.
pub(crate) fn original_objects(doc: &PdfDocument, pages: &[i32]) -> R<Vec<HashSet<i32>>> {
    pages.iter().map(|&p| reach(page_roots(doc, p)?, &[])).collect()
}

/// Erişilebilirlik değişmezi: silinen sayfaların özgün içeriğinden gelen her nesne, silmeden sonra ancak bir sayfanın (silinenlerin yeni
/// içeriği dahil) gerçekten boyadığı nesneler arasındaysa kalabilir. Boyama: içerik akışlarında adı geçen kaynaklar, iç içe Form'larda
/// aynı kural (Form'un `/Resources`u ortak bir sözlükse listelediği ama boyamadığı nesne sayılmaz). `/OutputIntents`, form
/// varsayılan yazı tipleri ve `/OCProperties` genel güvenli köklerdir. Başka yoldan (yapı ağacı `/Stm`, ad ağaçları …) ulaşılıyorsa
/// `Err(index)`: silinen sayfanın liste sırası.
pub(crate) fn check_invariant(doc: &PdfDocument, originals: &[HashSet<i32>], list_index: &[u32], reachable: &HashSet<i32>) -> Result<(), CoreError> {
    let mu = |_: mupdf::Error| CoreError::Internal("reachability check failed".into());
    if !originals.iter().any(|o| o.iter().any(|x| reachable.contains(x))) {
        return Ok(());
    }
    let mut walk = Walker::new(doc);
    for i in 0..doc.page_count().map_err(mu)? {
        walk.page(i).map_err(mu)?;
    }
    walk.take(global_roots(doc).map_err(mu)?, &[]).map_err(mu)?;
    for (original, index) in originals.iter().zip(list_index) {
        if original.iter().any(|x| reachable.contains(x) && !walk.objects.contains(x)) {
            return Err(CoreError::RedactUnsupportedContent(*index));
        }
    }
    Ok(())
}

/// Kaynağı sayfa içeriğinden bağımsız, her zaman güvenli köklerin başlıkları.
fn global_roots(doc: &PdfDocument) -> R<Vec<PdfObject>> {
    let catalog = doc.catalog()?;
    let mut roots = Vec::new();
    for key in ["OutputIntents", "OCProperties"] {
        roots.extend(catalog.get_dict(key)?);
    }
    if let Some(form) = catalog.get_dict("AcroForm")? {
        if let Some(defaults) = form.get_dict("DR")? {
            let defaults = resolved(&defaults)?;
            for key in ["Font", "Encoding"] {
                roots.extend(defaults.get_dict(key)?);
            }
        }
    }
    Ok(roots)
}

/// Boyama yürüyüşü: içerikte adı geçen kaynaklardan ulaşılan nesneleri toplar ve süzülemeyen bağlamda (desen, yumuşak maske, Type3
/// glifi ve bunların boyadığı Form'lar) görsel boyanıyor mu diye bakar. Yazı tipi, renk uzayı, ortak özellikler gibi zararsız kategoriler
/// adla süzülmez (tamamı sayılır); XObject, desen, grafik durumu ve Type3 yazı tipi yalnız adı kullanılıyorsa.
struct Walker<'a> {
    doc: &'a PdfDocument,
    /// (akış, süzülmez, devralınan kaynak kimliği): kaynağı olmayan akış her devralmada ayrı sayılır.
    seen: HashSet<(i32, bool, i32)>,
    objects: HashSet<i32>,
    unfilterable: bool,
    page: i32,
}

impl<'a> Walker<'a> {
    fn new(doc: &'a PdfDocument) -> Self {
        Walker { doc, seen: HashSet::new(), objects: HashSet::new(), unfilterable: false, page: 0 }
    }

    fn take(&mut self, roots: Vec<PdfObject>, skip: &[&[u8]]) -> R<()> {
        self.objects.extend(reach(roots, skip)?);
        Ok(())
    }

    fn note(&mut self, o: &PdfObject) -> R<()> {
        self.objects.extend(indirect_of(o)?);
        Ok(())
    }

    /// Sayfanın içeriği, kaynakları ve açıklamaları (görünüm akışları gerçek kullanımıyla).
    fn page(&mut self, index: i32) -> R<()> {
        self.page = index;
        let page = self.doc.find_page(index)?;
        self.take(page.get_dict("Contents")?.into_iter().collect(), &[])?;
        let res = page.get_dict_inheritable("Resources")?;
        if let Some(res) = &res {
            let names = content_names(self.doc, index)?.ok_or_else(|| mupdf::Error::InvalidArgument("page content not interpretable".into()))?;
            let names = expand_names(self.doc, res, names)?;
            self.resources(res, &names, false, 0)?;
        }
        for annot in annots_of(self.doc, index)? {
            let target = resolved(&annot)?;
            if !target.is_dict()? {
                continue;
            }
            self.note(&annot)?;
            let mut others = Vec::new();
            for k in 0..target.dict_len()? as i32 {
                let (Some(key), Some(value)) = (target.get_dict_key(k)?, target.get_dict_val(k)?) else { continue };
                if key.as_name()? != b"AP" {
                    others.push(value);
                }
            }
            self.take(others, &[b"AP"])?;
            for x in ap_streams(self.doc, &target)? {
                self.stream(x, res.as_ref(), false, 0)?;
            }
        }
        Ok(())
    }

    fn resources(&mut self, res: &PdfObject, names: &HashSet<Vec<u8>>, unfiltered: bool, depth: u8) -> R<()> {
        if depth > MAX_DEPTH {
            return Err(depth_error());
        }
        self.note(res)?;
        let dict = resolved(res)?;
        for i in 0..dict.dict_len()? as i32 {
            let (Some(key), Some(value)) = (dict.get_dict_key(i)?, dict.get_dict_val(i)?) else { continue };
            let key = key.as_name()?;
            if [&b"XObject"[..], b"Pattern", b"ExtGState", b"Font", b"Properties"].contains(&key.as_slice()) {
                self.category(&key, &value, res, names, unfiltered, depth)?;
            } else {
                self.take(vec![value], &[])?;
            }
        }
        Ok(())
    }

    fn category(&mut self, cat: &[u8], value: &PdfObject, res: &PdfObject, names: &HashSet<Vec<u8>>, unfiltered: bool, depth: u8) -> R<()> {
        self.note(value)?;
        let d = resolved(value)?;
        for i in 0..d.dict_len()? as i32 {
            let (Some(key), Some(v)) = (d.get_dict_key(i)?, d.get_dict_val(i)?) else { continue };
            let target = resolved(&v)?;
            let subtype = |want: &[u8]| -> R<bool> { Ok(target.get_dict("Subtype")?.is_some_and(|s| name_is(&s, want).unwrap_or(false))) };
            let used = names.contains(&key.as_name()?);
            match cat {
                b"XObject" if used && subtype(b"Form")? => match indirect_of(&v)? {
                    Some(x) => self.stream(x, Some(res), unfiltered, depth + 1)?,
                    None => self.take(vec![v], &[])?,
                },
                b"XObject" if used => {
                    self.take(vec![v], &[])?;
                    self.unfilterable |= unfiltered && subtype(b"Image")?;
                }
                b"Pattern" if used => {
                    let tiling = target.get_dict("PatternType")?.is_some_and(|t| t.as_int().unwrap_or(0) == 1);
                    match (tiling, indirect_of(&v)?) {
                        (true, Some(x)) => self.stream(x, Some(res), true, depth + 1)?,
                        _ => self.take(vec![v], &[])?,
                    }
                }
                b"ExtGState" if used => {
                    self.take(vec![v], &[b"SMask"])?;
                    if let Some(mask) = target.get_dict("SMask")? {
                        self.take(vec![mask.clone()], &[b"G"])?;
                        if let Some(g) = resolved(&mask)?.get_dict("G")? {
                            match indirect_of(&g)? {
                                Some(x) => self.stream(x, Some(res), true, depth + 1)?,
                                None => self.take(vec![g], &[])?,
                            }
                        }
                    }
                }
                b"Font" if subtype(b"Type3")? => {
                    if used {
                        self.type3(&v, &target, res, depth)?;
                    }
                }
                b"Font" => self.take(vec![v], &[])?,
                b"Properties" if used => self.take(vec![v], &[])?,
                _ => {}
            }
        }
        Ok(())
    }

    /// Type3 yazı tipi: glif akışlarının hepsi boyanmış sayılır; kendi kaynakları yoksa çizildiği bağlamınkini devralır.
    fn type3(&mut self, v: &PdfObject, font: &PdfObject, res: &PdfObject, depth: u8) -> R<()> {
        self.take(vec![v.clone()], &[b"Resources", b"CharProcs"])?;
        let cur = font.get_dict("Resources")?.unwrap_or_else(|| res.clone());
        let mut names = HashSet::new();
        if let Some(procs) = font.get_dict("CharProcs")? {
            self.note(&procs)?;
            let procs = resolved(&procs)?;
            for i in 0..procs.dict_len()? as i32 {
                let Some(p) = procs.get_dict_val(i)? else { continue };
                self.take(vec![p.clone()], &[])?;
                if let Some(x) = indirect_of(&p)? {
                    let data = stream_data(self.doc, x)?;
                    self.unfilterable |= has_inline_image(&data);
                    names.extend(names_in(&data));
                }
            }
        }
        let names = expand_names(self.doc, &cur, names)?;
        self.resources(&cur, &names, true, depth + 1)
    }

    /// Form, desen ya da yumuşak maske grubu: içeriği ve kaynakları (yoksa `parent`ınki) aynı kuralla yürünür.
    fn stream(&mut self, x: i32, parent: Option<&PdfObject>, unfiltered: bool, depth: u8) -> R<()> {
        if depth > MAX_DEPTH {
            return Err(depth_error());
        }
        let own = node(self.doc, x)?.get_dict("Resources")?;
        let inherited = match (&own, parent) {
            (None, Some(p)) => indirect_of(p)?.unwrap_or(-1 - self.page),
            _ => 0,
        };
        if !self.seen.insert((x, unfiltered, inherited)) {
            return Ok(());
        }
        self.take(vec![self.doc.new_indirect(x, 0)?], &[b"Resources"])?;
        let Some(cur) = own.or_else(|| parent.cloned()) else { return Ok(()) };
        let data = stream_data(self.doc, x)?;
        self.unfilterable |= unfiltered && has_inline_image(&data);
        let names = expand_names(self.doc, &cur, names_in(&data))?;
        self.resources(&cur, &names, unfiltered, depth + 1)
    }
}

// ---------------------------------------------------------------- sayfa kaynakları
/// Sayfa içeriğinde geçen bütün `/Ad` belirteçleri (`#hh` kaçışları çözülmüş).
fn names_in(data: &[u8]) -> HashSet<Vec<u8>> {
    let mut out = HashSet::new();
    let mut i = 0;
    while i < data.len() {
        if data[i] != b'/' {
            i += 1;
            continue;
        }
        let mut name = Vec::new();
        i += 1;
        while i < data.len() && !data[i].is_ascii_whitespace() && !b"()<>[]{}/%".contains(&data[i]) {
            let hex = data.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
            match (data[i], hex) {
                (b'#', Some(byte)) => {
                    name.push(byte);
                    i += 3;
                }
                _ => {
                    name.push(data[i]);
                    i += 1;
                }
            }
        }
        out.insert(name);
    }
    out
}

/// Budanan kategoriler: adla süzülen XObject, grafik durumu, desen, (yalnız Type3) yazı tipi ve işaretli içerik özellikleri
/// (ortak `/Resources`taki `/ActualText` taşıyan bir özellik, silinmeyen sayfa içeriğinde adı geçmiyorsa kalmamalı).
const PRUNED: [&str; 5] = ["XObject", "ExtGState", "Pattern", "Font", "Properties"];

fn is_type3(o: &PdfObject) -> R<bool> {
    Ok(resolved(o)?.get_dict("Subtype")?.is_some_and(|s| name_is(&s, b"Type3").unwrap_or(false)))
}

fn has_accessibility_text(obj: &PdfObject) -> R<bool> {
    for key in ["ActualText", "Alt", "E", "T"] {
        if obj.get_dict(key)?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

fn has_named_accessibility_text(obj: &PdfObject) -> R<bool> {
    if let Some(properties) = obj.get_dict("Properties")? {
        for i in 0..properties.dict_len()? as i32 {
            if let Some(entry) = properties.get_dict_val(i)? {
                if has_accessibility_text(&entry)? {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// Kaynak sözlüğünün budanabilir girdilerinin nesne numaraları.
fn listed_refs(res: &PdfObject) -> R<Vec<i32>> {
    let res_ref = indirect_of(res)?;
    let res = resolved(res)?;
    let mut out = Vec::new();
    for cat in PRUNED {
        let Some(d) = res.get_dict(cat)? else { continue };
        if cat == "Properties" {
            out.extend(indirect_of(&d)?);
        }
        let d = resolved(&d)?;
        for i in 0..d.dict_len()? as i32 {
            if let Some(v) = d.get_dict_val(i)? {
                if cat != "Font" || is_type3(&v)? {
                    out.extend(indirect_of(&v)?);
                }
                // Doğrudan özellik sözlüğü silinmiş metni taşıyorsa sızıntı kaynak sözlüğün kendisindedir.
                if cat == "Properties" && indirect_of(&v)?.is_none() && has_accessibility_text(&v)? {
                    out.extend(res_ref);
                }
            }
        }
    }
    Ok(out)
}

/// Kaynak sözlüğünün yerel kopyası: XObject, ExtGState, Pattern ve Type3 yazı tipi girdileri yalnız `used` adlarıyla (özgün anahtar
/// nesneleriyle), öteki girdiler olduğu gibi. Kullanılan bir Form XObject'in kendi `/Resources`u yoksa (kaynakları devralır) budama
/// güvenle yapılamaz: `None`.
fn pruned_resources(doc: &PdfDocument, res: &PdfObject, used: &HashSet<Vec<u8>>) -> R<Option<PdfObject>> {
    let res = resolved(res)?;
    let mut local = doc.new_dict()?;
    for i in 0..res.dict_len()? as i32 {
        let (Some(key), Some(value)) = (res.get_dict_key(i)?, res.get_dict_val(i)?) else { continue };
        let name = String::from_utf8_lossy(&key.as_name()?).into_owned();
        if !PRUNED.contains(&name.as_str()) {
            local.dict_put(key, value)?;
        }
    }
    for cat in PRUNED {
        let source = res.get_dict(cat)?;
        let Some(d) = source.as_ref().map(resolved).transpose()? else {
            if cat == "XObject" {
                local.dict_put("XObject", doc.new_dict()?)?;
            }
            continue;
        };
        let mut kept = doc.new_dict()?;
        for i in 0..d.dict_len()? as i32 {
            let (Some(key), Some(value)) = (d.get_dict_key(i)?, d.get_dict_val(i)?) else { continue };
            if cat == "Font" && !is_type3(&value)? {
                kept.dict_put(key, value)?;
                continue;
            }
            if !used.contains(&key.as_name()?) {
                continue;
            }
            let target = resolved(&value)?;
            if cat == "XObject" && target.get_dict("Subtype")?.is_some_and(|s| name_is(&s, b"Form").unwrap_or(false)) && target.get_dict("Resources")?.is_none() {
                return Ok(None);
            }
            kept.dict_put(key, value)?;
        }
        local.dict_put(cat, kept)?;
    }
    Ok(Some(local))
}

/// Akışın çözülmüş baytları (akış değilse boş).
fn stream_data(doc: &PdfDocument, x: i32) -> R<Vec<u8>> {
    let stream = doc.new_indirect(x, 0)?;
    if stream.is_stream()? { stream.read_stream() } else { Ok(Vec::new()) }
}

/// Sayfanın `/Contents` akışlarında geçen adlar. Tek akışlı `/Contents` başvurusu korunur (yalnız dizi kapsayıcısı çözülür).
/// Akış başvurusu olmayan parça varsa içerik yorumlanamaz: `None`.
fn content_names(doc: &PdfDocument, index: i32) -> R<Option<HashSet<Vec<u8>>>> {
    let mut names = HashSet::new();
    if let Some(raw) = doc.find_page(index)?.get_dict("Contents")? {
        let parts: Vec<PdfObject> = if resolved(&raw)?.is_array()? {
            let array = resolved(&raw)?;
            (0..array.len()? as i32).filter_map(|i| array.get_array(i).transpose()).collect::<R<_>>()?
        } else {
            vec![raw]
        };
        for part in parts {
            let Some(x) = indirect_of(&part)? else { return Ok(None) };
            names.extend(names_in(&stream_data(doc, x)?));
        }
    }
    Ok(Some(names))
}

/// `res` bağlamında kullanılan adlara, kaynak sözlüğü olmayan (bağlamınkini devralan) kullanılmış desenlerin ve Type3 yazı tiplerinin
/// içerik adlarını ekler (kendi `/Resources`u olanlar ayrı bağlamdır). Değişmeyene dek yinelenir.
fn expand_names(doc: &PdfDocument, res: &PdfObject, mut names: HashSet<Vec<u8>>) -> R<HashSet<Vec<u8>>> {
    let res = resolved(res)?;
    loop {
        let before = names.len();
        for category in ["Pattern", "Font"] {
            let Some(d) = res.get_dict(category)? else { continue };
            let d = resolved(&d)?;
            for i in 0..d.dict_len()? as i32 {
                let (Some(key), Some(value)) = (d.get_dict_key(i)?, d.get_dict_val(i)?) else { continue };
                if !names.contains(&key.as_name()?) {
                    continue;
                }
                let target = resolved(&value)?;
                if target.get_dict("Resources")?.is_some() {
                    continue;
                }
                let mut found = HashSet::new();
                if category == "Pattern" {
                    if let Some(x) = indirect_of(&value)? {
                        found.extend(names_in(&stream_data(doc, x)?));
                    }
                } else if let Some(procs) = target.get_dict("CharProcs")? {
                    let procs = resolved(&procs)?;
                    for k in 0..procs.dict_len()? as i32 {
                        if let Some(x) = procs.get_dict_val(k)?.map(|p| indirect_of(&p)).transpose()?.flatten() {
                            found.extend(names_in(&stream_data(doc, x)?));
                        }
                    }
                }
                names.extend(found);
            }
        }
        if names.len() == before {
            return Ok(names);
        }
    }
}

/// Sayfa içeriğinde geçen adlar ve kendi `/Resources`u olmayan (sayfa kaynaklarını devralan) görünüm akışlarının adları, kaynaksız
/// desen ve Type3 glifleriyle genişletilmiş. İçerik yorumlanamıyorsa `None`.
fn page_names(doc: &PdfDocument, index: i32) -> R<Option<HashSet<Vec<u8>>>> {
    let Some(mut names) = content_names(doc, index)? else { return Ok(None) };
    for annot in annots_of(doc, index)? {
        let target = resolved(&annot)?;
        if !target.is_dict()? {
            continue;
        }
        for x in ap_streams(doc, &target)? {
            if node(doc, x)?.get_dict("Resources")?.is_none() {
                names.extend(names_in(&stream_data(doc, x)?));
            }
        }
    }
    Ok(Some(match doc.find_page(index)?.get_dict_inheritable("Resources")? {
        Some(res) => expand_names(doc, &res, names)?,
        None => names,
    }))
}

/// Sayfanın kaynak sözlüğünü yerel kopyalar ve içeriğinde adı geçmeyen XObject girdilerini bırakır; budanamıyorsa `Ok(false)`.
fn prune_unused_xobjects(doc: &PdfDocument, index: i32) -> R<bool> {
    let mut page = doc.find_page(index)?;
    let Some(res) = page.get_dict_inheritable("Resources")? else { return Ok(true) };
    let Some(used) = page_names(doc, index)? else { return Ok(false) };
    match pruned_resources(doc, &res, &used)? {
        Some(local) => {
            page.dict_put("Resources", local)?;
            Ok(true)
        }
        None => Ok(false),
    }
}

/// Görünüm akışının (kendi `/Resources`u varsa) kaynaklarını aynı kuralla budar; paylaşılan sözlük yerinde değiştirilmez. Form'lar ve
/// görünüm akışları için ortak: yalnız yerel kopya akışın kendi `/Resources` girdisine yazılır.
fn prune_ap_stream(doc: &PdfDocument, x: i32) -> R<bool> {
    let mut stream = node(doc, x)?;
    let Some(res) = stream.get_dict("Resources")? else { return Ok(true) };
    let used = expand_names(doc, &res, names_in(&stream_data(doc, x)?))?;
    match pruned_resources(doc, &res, &used)? {
        Some(local) => {
            stream.dict_put("Resources", local)?;
            Ok(true)
        }
        None => Ok(false),
    }
}

/// Bir bağlamda (sayfa ya da akış kaynakları + kullanılan adlar) boyanan Form XObject'ler (yalnız akış başvurusu olanlar).
fn painted_forms(res: &PdfObject, names: &HashSet<Vec<u8>>) -> R<Vec<i32>> {
    let res = resolved(res)?;
    let Some(xobjects) = res.get_dict("XObject")? else { return Ok(Vec::new()) };
    let xobjects = resolved(&xobjects)?;
    let mut out = Vec::new();
    for i in 0..xobjects.dict_len()? as i32 {
        let (Some(key), Some(value)) = (xobjects.get_dict_key(i)?, xobjects.get_dict_val(i)?) else { continue };
        if names.contains(&key.as_name()?) && resolved(&value)?.get_dict("Subtype")?.is_some_and(|s| name_is(&s, b"Form").unwrap_or(false)) {
            out.extend(indirect_of(&value)?);
        }
    }
    Ok(out)
}

/// Silinmeyen sayfanın ya da görünüm akışının boyadığı Form'ların (iç içe dahil) kendi `/Resources`u özgün nesnelerden birini
/// listeliyorsa budanır: ortak bir sözlük, boyanmayan silinmiş görseli canlı tutmasın. Budanamıyorsa Sil reddedilir.
fn prune_forms(
    doc: &PdfDocument,
    res: &PdfObject,
    names: &HashSet<Vec<u8>>,
    owner_of: &dyn Fn(&[i32]) -> Option<usize>,
    list_index: &[u32],
    seen: &mut HashSet<(i32, i32)>,
    depth: u8,
) -> Result<(), CoreError> {
    let mu = |_: mupdf::Error| CoreError::Internal("resource preparation failed".into());
    if depth > MAX_DEPTH {
        return Err(CoreError::Internal("form nesting too deep".into()));
    }
    for x in painted_forms(res, names).map_err(mu)? {
        // Kaynaksız Form her devralınan kaynak sözlüğüyle ayrı yürünür (anahtar: devralınan kaynağın nesne numarası; doğrudan
        // sözlükte yinelenenler derinlik sınırıyla durur).
        let own = node(doc, x).and_then(|n| n.get_dict("Resources")).map_err(mu)?;
        let ctx = match &own {
            Some(_) => Some(0),
            None => indirect_of(res).map_err(mu)?,
        };
        if ctx.is_some_and(|c| !seen.insert((x, c))) {
            continue;
        }
        if let Some(own) = own {
            if let Some(owner) = owner_of(&listed_refs(&own).map_err(mu)?) {
                if !prune_ap_stream(doc, x).map_err(mu)? {
                    return Err(CoreError::RedactUnsupportedContent(list_index[owner]));
                }
            }
        }
        let cur = node(doc, x).and_then(|n| n.get_dict("Resources")).map_err(mu)?.unwrap_or_else(|| res.clone());
        let inner = stream_data(doc, x).and_then(|d| expand_names(doc, &cur, names_in(&d))).map_err(mu)?;
        prune_forms(doc, &cur, &inner, owner_of, list_index, seen, depth + 1)?;
    }
    Ok(())
}

/// Silinen sayfalar kaynaklarını yerel alır. Silinmeyen bir sayfa ya da görünüm akışı özgün nesnelerden birini kaynak olarak listeliyorsa
/// ona özgü bir kaynak sözlüğü verilir ve içeriğinde adı geçmeyen XObject'ler bırakılır (kullanmadığı görseli tutmasın); aynısı
/// boyadıkları Form'ların kaynakları için yinelenir. Budanamıyorsa Sil reddedilir. Sonra Pages düğümlerinden miras `/Resources` kaldırılır.
pub(crate) fn prepare_resources(doc: &PdfDocument, erased: &[i32], originals: &[HashSet<i32>], list_index: &[u32]) -> Result<(), CoreError> {
    let mu = resource_error;
    let count = doc.page_count().map_err(mu)?;
    let mut inherits = false;
    for &i in erased {
        inherits |= doc.find_page(i).and_then(|p| p.get_dict("Resources")).map_err(mu)?.is_none();
    }
    // Miras alan (kendi `/Resources`u olmayan) sayfalar kaynaklarını başvuruyla yerel alır; Pages düğümü temizlenince kaybolmasınlar.
    if inherits {
        for i in 0..count {
            let mut page = doc.find_page(i).map_err(mu)?;
            if page.get_dict("Resources").map_err(mu)?.is_none() {
                if let Some(inherited) = page.get_dict_inheritable("Resources").map_err(mu)? {
                    page.dict_put("Resources", inherited).map_err(mu)?;
                }
            }
        }
    }
    let owner_of = |refs: &[i32]| originals.iter().position(|o| refs.iter().any(|x| o.contains(x)));
    let mut seen = HashSet::new();
    for i in (0..count).filter(|i| !erased.contains(i)) {
        let res = doc.find_page(i).and_then(|p| p.get_dict_inheritable("Resources")).map_err(mu)?;
        if let Some(owner) = res.as_ref().map(listed_refs).transpose().map_err(mu)?.and_then(|refs| owner_of(&refs)) {
            if !prune_unused_xobjects(doc, i).map_err(mu)? {
                return Err(CoreError::RedactUnsupportedContent(list_index[owner]));
            }
        }
        // Sayfanın boyadığı Form'lar (budamadan sonraki kaynaklarla).
        let (Some(res), Some(names)) = (doc.find_page(i).and_then(|p| p.get_dict_inheritable("Resources")).map_err(mu)?, page_names(doc, i).map_err(mu)?) else { continue };
        prune_forms(doc, &res, &names, &owner_of, list_index, &mut seen, 0)?;
    }
    // Kalan açıklamaların görünüm akışları (her sayfada): kendi `/Resources`u özgün nesneleri listeliyorsa budanır; boyadıkları Form'lar da.
    for i in 0..count {
        let page_res = doc.find_page(i).and_then(|p| p.get_dict_inheritable("Resources")).map_err(mu)?;
        for annot in annots_of(doc, i).map_err(mu)? {
            let target = resolved(&annot).map_err(mu)?;
            if !target.is_dict().map_err(mu)? {
                continue;
            }
            for x in ap_streams(doc, &target).map_err(mu)? {
                if let Some(res) = node(doc, x).and_then(|n| n.get_dict("Resources")).map_err(mu)? {
                    if let Some(owner) = owner_of(&listed_refs(&res).map_err(mu)?) {
                        if !prune_ap_stream(doc, x).map_err(mu)? {
                            return Err(CoreError::RedactUnsupportedContent(list_index[owner]));
                        }
                    }
                }
                let Some(cur) = node(doc, x).and_then(|n| n.get_dict("Resources")).map_err(mu)?.or_else(|| page_res.clone()) else { continue };
                let names = stream_data(doc, x).and_then(|d| expand_names(doc, &cur, names_in(&d))).map_err(mu)?;
                prune_forms(doc, &cur, &names, &owner_of, list_index, &mut seen, 0)?;
            }
        }
    }
    if inherits {
        let Some(root) = doc.catalog().and_then(|c| c.get_dict("Pages")).map_err(mu)?.map(|p| resolved(&p)).transpose().map_err(mu)? else {
            return Err(CoreError::Internal("page tree missing".into()));
        };
        let mut stack = vec![(root, 0u8)];
        while let Some((mut node, depth)) = stack.pop() {
            if depth > MAX_DEPTH {
                return Err(CoreError::Internal("page tree too deep".into()));
            }
            if let Some(kids) = node.get_dict("Kids").map_err(mu)? {
                node.dict_delete("Resources").map_err(mu)?;
                for i in 0..kids.len().map_err(mu)? as i32 {
                    if let Some(kid) = kids.get_array(i).map_err(mu)?.map(|k| resolved(&k)).transpose().map_err(mu)? {
                        stack.push((kid, depth + 1));
                    }
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn prepare_correction_resources(doc: &mut PdfDocument, page: i32, index: u32) -> Result<(), CoreError> {
    let mut owner = doc.find_page(page).map_err(resource_error)?;
    for _ in 0..=MAX_DEPTH {
        if let Some(resources) = owner.get_dict("Resources").map_err(resource_error)? {
            if !scan_graph(vec![resources.clone()], &[], &mut HashSet::new(), has_named_accessibility_text)
                .map_err(resource_error)?
            {
                return Ok(());
            }
            // Doğrudan miras sözlüğü de ortak kaynak denetiminde tanınabilmeli.
            if !resources.is_indirect().map_err(resource_error)? {
                owner.dict_put("Resources", doc.add_object(&resources).map_err(resource_error)?).map_err(resource_error)?;
            }
            let originals = original_objects(doc, &[page]).map_err(resource_error)?;
            return prepare_resources(doc, &[page], &originals, &[index]);
        }
        let Some(parent) = owner.get_dict("Parent").map_err(resource_error)? else { return Ok(()) };
        owner = parent;
    }
    Err(CoreError::RedactUnsupportedContent(index))
}

fn resource_error(_: mupdf::Error) -> CoreError {
    CoreError::Internal("resource preparation failed".into())
}

// ---------------------------------------------------------------- MuPDF'in süzmediği içerik
fn is_regular(b: u8) -> bool {
    !b.is_ascii_whitespace() && !b"()<>[]{}/%".contains(&b)
}

/// Akışta (herhangi bir yerde) satır içi görsel başlangıcı `BI` belirteci var mı. Muhafazakâr: dizge içindeki `BI` de sayılır.
fn has_inline_image(data: &[u8]) -> bool {
    data.windows(2).enumerate().any(|(i, w)| w == b"BI" && (i == 0 || !is_regular(data[i - 1])) && data.get(i + 2).is_none_or(|b| !is_regular(*b)))
}

/// MuPDF desen, yumuşak maske ve Type3 glif içinde süzme yapmaz. Sayfanın içeriğinde gerçekten kullanılan desenlerde, yumuşak
/// maskelerde (`/G` grubu), Type3 yazı tiplerinde ve bunların boyadığı Form'larda görsel (XObject görseli ya da satır içi `BI`)
/// varsa `true`. Yalnız vektör içeren desen, maske ve Type3 yazı tipine izin verilir; kullanılmayan kaynaklar sayılmaz.
pub(crate) fn has_unfilterable_content(doc: &PdfDocument, page: i32) -> R<bool> {
    let Some(res) = doc.find_page(page)?.get_dict_inheritable("Resources")? else { return Ok(false) };
    let Some(names) = page_names(doc, page)? else { return Ok(true) };
    let mut walk = Walker::new(doc);
    walk.page = page;
    walk.resources(&res, &names, false, 0)?;
    Ok(walk.unfilterable)
}

/// Alan ve harfler aynı sayfa çerçevesinde karşılaştırılır. Sayfa bir kez çalıştırılır; döner: alana değen metni olan ilk alanın sırası.
pub(crate) fn unreachable_text_in(doc: &PdfDocument, page: i32, index: u32, rects: &[crate::RectPt]) -> Result<Option<usize>, CoreError> {
    let inspect = || -> R<Option<usize>> {
        let p = doc.load_pdf_page(page)?;
        let rotation = p.rotation()?.rem_euclid(360) as u16;
        let bounds = p.bounds()?;
        let frame = crate::workspace::rotated(crate::document::SizePt { width: bounds.x1 - bounds.x0, height: bounds.y1 - bounds.y0 }, rotation);
        let areas: Vec<mupdf::Rect> = rects
            .iter()
            .map(|rect| {
                let rect = crate::text::rotate_rect(*rect, frame, rotation);
                mupdf::Rect::new(rect.x + bounds.x0, rect.y + bounds.y0, rect.x + rect.w + bounds.x0, rect.y + rect.h + bounds.y0)
            })
            .collect();
        // İlk isabet içerik sırasındadır; sıradaki en küçük alanı bulmak için öncekilerle yeniden bakılır (yalnız ret durumunda).
        let mut first = doc.unreachable_text_in(page, &areas)?;
        while let Some(i) = first {
            match doc.unreachable_text_in(page, &areas[..i])? {
                Some(j) => first = Some(j),
                None => break,
            }
        }
        Ok(first)
    };
    inspect().map_err(|_| CoreError::RedactFailed(index))
}

// ---------------------------------------------------------------- silinen nesnelere giden başvurular
pub(crate) fn annot_refs(doc: &PdfDocument, page: i32) -> R<HashSet<i32>> {
    let mut out = HashSet::new();
    if let Some(annots) = doc.find_page(page)?.get_dict("Annots")? {
        let annots = resolved(&annots)?;
        for i in 0..annots.len()? as i32 {
            if let Some(e) = annots.get_array(i)? {
                out.extend(indirect_of(&e)?);
            }
        }
    }
    Ok(out)
}

/// Silinmiş bir nesnenin açılır notları: hiçbir sayfa `/Annots` dizisinde, `/Parent`i silinmiş `Popup` kalmasın (tek tarama).
fn add_orphan_popups(doc: &PdfDocument, dead: &mut HashSet<i32>) -> R<()> {
    for page in 0..doc.page_count()? {
        let Some(annots) = doc.find_page(page)?.get_dict("Annots")? else { continue };
        let annots = resolved(&annots)?;
        for i in 0..annots.len()? as i32 {
            let Some(x) = annots.get_array(i)?.map(|e| indirect_of(&e)).transpose()?.flatten() else { continue };
            let annot = node(doc, x)?;
            let popup = annot.get_dict("Subtype")?.is_some_and(|s| name_is(&s, b"Popup").unwrap_or(false));
            if popup && annot.get_dict("Parent")?.map(|p| indirect_of(&p)).transpose()?.flatten().is_some_and(|p| dead.contains(&p)) {
                dead.insert(x);
            }
        }
    }
    Ok(())
}

/// Bir OBJR yapı öğesi silinmiş bir nesneyi mi gösteriyor.
fn dead_objr(e: &PdfObject, dead: &HashSet<i32>) -> R<bool> {
    let e = resolved(e)?;
    if !e.is_dict()? {
        return Ok(false);
    }
    let Some(t) = e.get_dict("Type")? else { return Ok(false) };
    if !name_is(&t, b"OBJR")? {
        return Ok(false);
    }
    Ok(match e.get_dict("Obj")? {
        Some(o) => indirect_of(&o)?.is_some_and(|x| dead.contains(&x)),
        None => false,
    })
}

enum Edit {
    Element(i32),
    /// Özgün anahtar nesnesi; `true`: `/IRT` (yanıt türü `/RT` de gider).
    Key(PdfObject, bool),
}

/// Trailer'dan ulaşılan her nesneyi tek geçişte dolaşır (yinelemeli, ziyaret kümeli); silinmiş nesnelere giden başvuruları toplar ve
/// `fix` ise toplu uygular: dizide öğeyi, sözlükte anahtarı (özgün anahtar nesnesiyle) kaldırır; silinmiş nesneyi gösteren OBJR öğesi
/// ana `/K`sından da çıkar, `/IRT` ile birlikte `/RT` de gider. Döner: (bulunan başvuru sayısı, ulaşılan nesne numaraları).
fn walk(doc: &PdfDocument, dead: &HashSet<i32>, fix: bool) -> R<(usize, HashSet<i32>)> {
    let mut hits = 0;
    let mut seen: HashSet<i32> = HashSet::new();
    let mut stack: Vec<PdfObject> = vec![doc.trailer()?];
    let mut held: Vec<PdfObject> = Vec::new();
    let mut edits: Vec<(usize, Edit)> = Vec::new();
    let mut steps = 0usize;
    while let Some(o) = stack.pop() {
        steps += 1;
        if steps > MAX_STEPS {
            return Err(depth_error());
        }
        let mut children: Vec<PdfObject> = Vec::new();
        let mut mine: Vec<Edit> = Vec::new();
        if o.is_array()? {
            for i in (0..o.len()? as i32).rev() {
                let Some(e) = o.get_array(i)? else { continue };
                if !dead.is_empty() && (indirect_of(&e)?.is_some_and(|x| dead.contains(&x)) || dead_objr(&e, dead)?) {
                    hits += 1;
                    mine.push(Edit::Element(i));
                } else {
                    children.push(e);
                }
            }
        } else if o.is_dict()? {
            for i in 0..o.dict_len()? as i32 {
                let (Some(key), Some(v)) = (o.get_dict_key(i)?, o.get_dict_val(i)?) else { continue };
                if !dead.is_empty() && (indirect_of(&v)?.is_some_and(|x| dead.contains(&x)) || dead_objr(&v, dead)?) {
                    hits += 1;
                    let reply = key.as_name()? == b"IRT";
                    mine.push(Edit::Key(key, reply));
                } else {
                    children.push(v);
                }
            }
        }
        if !mine.is_empty() {
            held.push(o);
            edits.extend(mine.into_iter().map(|e| (held.len() - 1, e)));
        }
        for c in children {
            if let Some(x) = indirect_of(&c)? {
                if seen.insert(x) {
                    if let Some(r) = c.resolve()? {
                        stack.push(r);
                    }
                }
            } else if c.is_array()? || c.is_dict()? {
                stack.push(c);
            }
        }
    }
    if fix {
        // Toplu uygulama: her dizide öğeler büyükten küçüğe silinir (kaymasın); sözlük anahtarları özgün nesneleriyle.
        for (owner, edit) in edits {
            match edit {
                Edit::Element(i) => held[owner].array_delete(i)?,
                Edit::Key(key, reply) => {
                    held[owner].dict_delete(key)?;
                    if reply {
                        held[owner].dict_delete("RT")?;
                    }
                }
            }
        }
    }
    Ok((hits, seen))
}

/// Silinen her nesneye (açıklama, açılır not, form kutusu, MuPDF'in kaldırdığı bağlantı) giden başvuruları belgenin her yerinden
/// süpürür ve ulaşılabilir hiçbir silinmiş nesne kalmadığını doğrular. Döner: trailer'dan ulaşılan nesne numaraları.
pub(crate) fn purge_dead(doc: &PdfDocument, dead: &mut HashSet<i32>) -> R<HashSet<i32>> {
    if !dead.is_empty() {
        add_orphan_popups(doc, dead)?;
        walk(doc, dead, true)?;
    }
    let (hits, seen) = walk(doc, dead, false)?;
    if hits > 0 {
        return Err(mupdf::Error::InvalidArgument("deleted object still reachable".into()));
    }
    Ok(seen)
}
