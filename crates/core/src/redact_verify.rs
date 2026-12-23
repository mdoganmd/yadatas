//! Silmeli kaydın doğrulaması: yazılan dosyada silinen içerik aranır (arama, metin çıkarma, ham baytlar, açılmış akışlar, sayfa dışı
//! yerler) ve silinmeyen harflerin yeri karşılaştırılır. Silinen metin içeriktir: hata metnine ve günlüğe yazılmaz; her hata yalnız
//! `RedactVerifyFailed` (okunamayan nesne, akış ya da xref dahil: hiçbir yol sessizce atlanmaz) ya da `RedactUnsupportedImage` olur.
use crate::document::{Document, SizePt};
use crate::drafts::Applied;
use crate::error::CoreError;
use crate::produce::{filter_names, is_codec_filter, is_image_stream, is_xml_metadata, WriteRequest};
use crate::redact::{frame_lines_with, letter_in_rects, painted_left, text_only_letter_in_rects, unmatched_kept};
use crate::redact_find::{fold_str, word_tokens};
use crate::text::TextLine;
use crate::workspace::Workspace;
use mupdf::pdf::{PdfDocument, PdfObject};
use mupdf::TextPageFlags;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Ham ve akış taramasına girecek en kısa dizgi (karakter): daha kısası rastgele baytlarla çakışır, yalnız sayfa sayımıyla ve harf yeriyle denetlenir.
// shortcut: yalnız rakamlardan oluşan kısa dizgi (ör. "1500") nesne numaraları, /Length ve koordinatlarla çakışıp kaydı kalıcı reddettirebilir;
// gerçek belgede görülürse ham/akış taramasında rakam dizgileri için sözcük sınırı ya da daha uzun alt sınır eklenir.
const MIN_RAW_CHARS: usize = 4;

fn fail<E>(_: E) -> CoreError {
    CoreError::RedactVerifyFailed
}

// ---------------------------------------------------------------- iğneler
struct Needle {
    /// Türkçe ve düz küçük harfe katlanmış dizgi.
    tr: String,
    plain: String,
    /// Ön süzgeç: katlanmış iğnedeki en uzun ASCII dizisi (küçük harf). `i`, `f`, `l`, `s`, `t` ve `k` dahil değildir: bunların ASCII
    /// olmayan karşılıkları katlamada ASCII'ye döner (İ, bağlaçlar ﬁ ﬂ ﬆ, Kelvin işareti), yani ham baytlarda o harf görünmeyebilir.
    anchor: Option<Vec<u8>>,
    /// Ham ve akış taramasına girer.
    long: bool,
    /// Bu iğneyi içeren bir bayt dizisinin en az uzunluğu (en çok üç harfe açılan bir bağlaç tek bayt olabilir).
    min_bytes: usize,
}

impl Needle {
    fn new(text: &str) -> Option<Needle> {
        let (tr, plain) = (fold_str(text, true), fold_str(text, false));
        if tr.trim().is_empty() {
            return None;
        }
        let (mut best, mut cur): (Vec<u8>, Vec<u8>) = (vec![], vec![]);
        for c in tr.chars().chain(std::iter::once(' ')) {
            if c.is_ascii() && !c.is_ascii_whitespace() && !matches!(c, 'i' | 'f' | 'l' | 's' | 't' | 'k') {
                cur.push(c as u8);
            } else {
                if cur.len() > best.len() {
                    best = std::mem::take(&mut cur);
                }
                cur.clear();
            }
        }
        Some(Needle {
            min_bytes: (tr.chars().count() / 3).max(1),
            long: text.chars().count() >= MIN_RAW_CHARS,
            anchor: (!best.is_empty()).then_some(best),
            tr,
            plain,
        })
    }
}

/// Aynı katlanmış dizgiyi bir kez tutar; yalnız boşluk olanlar düşer.
fn needles_of(texts: impl Iterator<Item = String>) -> Vec<Needle> {
    let mut seen = std::collections::HashSet::new();
    texts.filter_map(|t| Needle::new(&t)).filter(|n| seen.insert(n.tr.clone())).collect()
}

// ---------------------------------------------------------------- kodlamalar
fn pdfdoc_char(b: u8) -> char {
    match b {
        0x18 => '\u{02D8}',
        0x19 => '\u{02C7}',
        0x1A => '\u{02C6}',
        0x1B => '\u{02D9}',
        0x1C => '\u{02DD}',
        0x1D => '\u{02DB}',
        0x1E => '\u{02DA}',
        0x1F => '\u{02DC}',
        0x80 => '\u{2022}',
        0x81 => '\u{2020}',
        0x82 => '\u{2021}',
        0x83 => '\u{2026}',
        0x84 => '\u{2014}',
        0x85 => '\u{2013}',
        0x86 => '\u{0192}',
        0x87 => '\u{2044}',
        0x88 => '\u{2039}',
        0x89 => '\u{203A}',
        0x8A => '\u{2212}',
        0x8B => '\u{2030}',
        0x8C => '\u{201E}',
        0x8D => '\u{201C}',
        0x8E => '\u{201D}',
        0x8F => '\u{2018}',
        0x90 => '\u{2019}',
        0x91 => '\u{201A}',
        0x92 => '\u{2122}',
        0x93 => '\u{FB01}',
        0x94 => '\u{FB02}',
        0x95 => '\u{0141}',
        0x96 => '\u{0152}',
        0x97 => '\u{0160}',
        0x98 => '\u{0178}',
        0x99 => '\u{017D}',
        0x9A => '\u{0131}',
        0x9B => '\u{0142}',
        0x9C => '\u{0153}',
        0x9D => '\u{0161}',
        0x9E => '\u{017E}',
        0xA0 => '\u{20AC}',
        b => b as char,
    }
}

/// Bir bayt dizisini metin olarak okuma biçimleri: PDFDocEncoding, UTF-8, UTF-16BE ve LE (BOM'lu ve BOM'suz; 0 ve 1 bayt kayık).
fn views(b: &[u8]) -> Vec<String> {
    let mut v: Vec<String> = vec![b.iter().map(|x| pdfdoc_char(*x)).collect(), String::from_utf8_lossy(b).into_owned()];
    for off in 0..2usize {
        if b.len() > off + 1 {
            let s = &b[off..];
            let units = |f: fn([u8; 2]) -> u16| char::decode_utf16(s.as_chunks::<2>().0.iter().map(|c| f(*c))).map(|r| r.unwrap_or('\u{1}')).collect::<String>();
            v.push(units(u16::from_be_bytes));
            v.push(units(u16::from_le_bytes));
        }
    }
    v
}

fn find_ci(h: &[u8], pat: &[u8]) -> bool {
    if pat.is_empty() || h.len() < pat.len() {
        return false;
    }
    (0..=h.len() - pat.len()).any(|i| h[i].eq_ignore_ascii_case(&pat[0]) && pat.iter().zip(&h[i..]).all(|(a, b)| a.eq_ignore_ascii_case(b)))
}

/// Ön süzgeç (üst küme): çapa bayt, UTF-16BE ya da UTF-16LE biçiminde (büyük/küçük harf duyarsız) var mı.
fn maybe_contains(b: &[u8], anchor: &[u8]) -> bool {
    let be: Vec<u8> = anchor.iter().flat_map(|c| [0, *c]).collect();
    let le: Vec<u8> = anchor.iter().flat_map(|c| [*c, 0]).collect();
    find_ci(b, anchor) || find_ci(b, &be) || find_ci(b, &le)
}

// ---------------------------------------------------------------- PDF dizgeleri
struct Runs {
    strings: Vec<Vec<u8>>,
    /// Akışın kendi yapısını koruyan tek birleşim: bitişik `Tj`/`TJ` parçaları boşluksuz, −200'den küçük kaydırma ve satır/konum
    /// işlemleri (`Td`, `TD`, `T*`, `'`, `"`, `Tm`, `BT`) tek boşluk.
    joined: Vec<u8>,
}

fn push_run(r: &mut Runs, space: &mut bool, s: Vec<u8>) {
    if *space && r.joined.last().is_some_and(|c| *c != b' ') {
        r.joined.push(b' ');
    }
    *space = false;
    r.joined.extend(&s);
    r.strings.push(s);
}

fn parse_literal(raw: &[u8], i: &mut usize) -> Vec<u8> {
    let n = raw.len();
    let mut out = vec![];
    *i += 1;
    let mut depth = 1;
    while *i < n && depth > 0 {
        let c = raw[*i];
        match c {
            b'\\' if *i + 1 < n => {
                *i += 1;
                let e = raw[*i];
                match e {
                    b'n' => out.push(b'\n'),
                    b'r' => out.push(b'\r'),
                    b't' => out.push(b'\t'),
                    b'b' => out.push(8),
                    b'f' => out.push(12),
                    b'0'..=b'7' => {
                        let mut val = u32::from(e - b'0');
                        let mut k = 0;
                        while k < 2 && *i + 1 < n && (b'0'..=b'7').contains(&raw[*i + 1]) {
                            *i += 1;
                            val = val * 8 + u32::from(raw[*i] - b'0');
                            k += 1;
                        }
                        out.push(val as u8);
                    }
                    // Ters bölü + satır sonu: satır devamı (CR LF tek).
                    b'\r' => {
                        if *i + 1 < n && raw[*i + 1] == b'\n' {
                            *i += 1;
                        }
                    }
                    b'\n' => {}
                    other => out.push(other),
                }
            }
            b'\r' => {
                out.push(b'\n');
                if *i + 1 < n && raw[*i + 1] == b'\n' {
                    *i += 1;
                }
            }
            b'(' => {
                depth += 1;
                out.push(c);
            }
            b')' => {
                depth -= 1;
                if depth > 0 {
                    out.push(c);
                }
            }
            _ => out.push(c),
        }
        *i += 1;
    }
    out
}

fn parse_hex(raw: &[u8], i: &mut usize) -> Vec<u8> {
    let n = raw.len();
    *i += 1;
    let mut hex = vec![];
    while *i < n && raw[*i] != b'>' {
        if raw[*i].is_ascii_hexdigit() {
            hex.push(raw[*i]);
        }
        *i += 1;
    }
    *i += 1;
    if hex.len() % 2 == 1 {
        hex.push(b'0');
    }
    hex.chunks(2).map(|p| std::str::from_utf8(p).ok().and_then(|s| u8::from_str_radix(s, 16).ok()).unwrap_or(0)).collect()
}

/// PDF dizgelerini (düz, kaçışlı, sekizlik, onaltılık) çözer; ayrı `Tj` işlemlerini ve `TJ` dizilerini birleştirir.
fn decode_runs(raw: &[u8]) -> Runs {
    let n = raw.len();
    let mut r = Runs { strings: vec![], joined: vec![] };
    let (mut i, mut in_arr, mut space) = (0usize, false, false);
    while i < n {
        match raw[i] {
            b'%' => {
                while i < n && raw[i] != b'\n' && raw[i] != b'\r' {
                    i += 1;
                }
            }
            b'[' => {
                in_arr = true;
                i += 1;
            }
            b']' => {
                in_arr = false;
                i += 1;
            }
            b'(' => {
                let s = parse_literal(raw, &mut i);
                push_run(&mut r, &mut space, s);
            }
            b'<' if i + 1 < n && raw[i + 1] != b'<' => {
                let s = parse_hex(raw, &mut i);
                push_run(&mut r, &mut space, s);
            }
            b'<' => i += 2,
            b'-' | b'+' | b'.' | b'0'..=b'9' if in_arr => {
                let st = i;
                while i < n && (raw[i].is_ascii_digit() || matches!(raw[i], b'-' | b'+' | b'.')) {
                    i += 1;
                }
                if std::str::from_utf8(&raw[st..i]).ok().and_then(|s| s.parse::<f32>().ok()).is_some_and(|v| v < -200.0) {
                    space = true;
                }
            }
            b'/' => {
                i += 1;
                while i < n && !raw[i].is_ascii_whitespace() && !matches!(raw[i], b'/' | b'(' | b')' | b'<' | b'>' | b'[' | b']') {
                    i += 1;
                }
            }
            c if c.is_ascii_alphabetic() || matches!(c, b'*' | b'\'' | b'"') => {
                let st = i;
                while i < n && (raw[i].is_ascii_alphanumeric() || matches!(raw[i], b'*' | b'\'' | b'"')) {
                    i += 1;
                }
                if matches!(&raw[st..i], b"Td" | b"TD" | b"T*" | b"'" | b"\"" | b"Tm" | b"BT") {
                    space = true;
                }
            }
            _ => i += 1,
        }
    }
    r
}

// ---------------------------------------------------------------- tarama
/// XML varlıkları: `&#77;`, `&#x4D;` ve beş adlandırılmış varlık (XMP metni ve öznitelikleri).
fn xml_unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let Some(end) = rest.find(';').filter(|e| *e <= 48) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let name = &rest[1..end];
        let ch = match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => name
                .strip_prefix('#')
                .and_then(|n| match n.strip_prefix(['x', 'X']) {
                    Some(h) => u32::from_str_radix(h, 16).ok(),
                    None => n.parse().ok(),
                })
                .and_then(char::from_u32),
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Görünüm eşleşmesi. `xml`: XML varlıkları çözülmüş biçim de denenir.
fn view_hits(view: &str, needles: &[&Needle], xml: bool) -> bool {
    let hit = |v: &str| {
        let (tr, plain) = (fold_str(v, true), fold_str(v, false));
        needles.iter().any(|n| tr.contains(&n.tr) || plain.contains(&n.plain))
    };
    hit(view) || (xml && view.contains('&') && hit(&xml_unescape(view)))
}

/// Değerin sözcüklerinden biri bir sözcük iğnesiyle tam eşleşiyor mu (önce birleştirme ve katlama, sonra bölme).
fn tokens_hit(value: &str, tokens: &[&Needle]) -> bool {
    !tokens.is_empty() && word_tokens(value).iter().any(|w| {
        let (tr, plain) = (fold_str(w, true), fold_str(w, false));
        tokens.iter().any(|n| n.tr == tr || n.plain == plain)
    })
}

/// Çözülmüş bir dizge değeri (her kodlamada okunur) için `tokens_hit`.
fn value_tokens_hit(b: &[u8], tokens: &[&Needle]) -> bool {
    !tokens.is_empty() && views(b).iter().any(|v| tokens_hit(v, tokens))
}

/// XMP'nin metin ve öznitelik DEĞERLERİ (öğe ve öznitelik adları değil), varlıkları çözülmüş.
fn xml_values(x: &str) -> Vec<String> {
    let (mut out, mut text, mut val) = (Vec::new(), String::new(), String::new());
    let (mut in_tag, mut quote) = (false, None);
    for c in x.chars() {
        match (in_tag, quote) {
            (false, _) if c == '<' => {
                in_tag = true;
                out.push(std::mem::take(&mut text));
            }
            (false, _) => text.push(c),
            (true, Some(q)) if c == q => {
                quote = None;
                out.push(std::mem::take(&mut val));
            }
            (true, Some(_)) => val.push(c),
            (true, None) if c == '"' || c == '\'' => quote = Some(c),
            (true, None) if c == '>' => in_tag = false,
            _ => {}
        }
    }
    out.push(text);
    out.iter().map(|v| xml_unescape(v)).collect()
}

fn xmp_tokens_hit(b: &[u8], tokens: &[&Needle]) -> bool {
    !tokens.is_empty() && views(b).iter().any(|v| xml_values(v).iter().any(|x| tokens_hit(x, tokens)))
}

/// Ön süzgeç varlık çözen yolda uygulanmaz: çapa, varlıkla kodlanmış harfleri göremez.
fn candidate_hit(b: &[u8], needles: &[&Needle], xml: bool, prefilter: bool) -> bool {
    let filter = prefilter && !xml;
    let live: Vec<&Needle> = needles.iter().copied().filter(|n| b.len() >= n.min_bytes && (!filter || n.anchor.as_ref().is_none_or(|a| maybe_contains(b, a)))).collect();
    !live.is_empty() && views(b).iter().any(|v| view_hits(v, &live, xml))
}

// shortcut: UTF-16 dizgilerde araya konan tek baytlık boşluk iki baytlık hizayı bozar; boşluktan sonraki parça ancak öbür bayt kaymasıyla okunur.
/// `data`yı her kodlamada tarar: ham baytlar, tek tek çözülmüş dizgeler ve (`joined`) birleştirilmiş gösterme işlemleri.
fn scan(data: &[u8], needles: &[&Needle], joined: bool, xml: bool, prefilter: bool) -> bool {
    if needles.is_empty() || data.is_empty() {
        return false;
    }
    let runs = decode_runs(data);
    let mut parts: Vec<&[u8]> = vec![data];
    parts.extend(runs.strings.iter().map(Vec::as_slice));
    if joined {
        parts.push(&runs.joined);
    }
    parts.into_iter().any(|b| candidate_hit(b, needles, xml, prefilter))
}

fn name_of(o: &PdfObject, key: &str) -> Result<Option<Vec<u8>>, CoreError> {
    o.get_dict(key).map_err(fail)?.filter(|v| v.is_name().unwrap_or(false)).map(|v| v.as_name().map_err(fail)).transpose()
}

/// Süzgeç dizisinde `JPXDecode` başka bir süzgeçle birlikte mi (MuPDF yazarken bunu açmadan ham kopyalar).
fn jpx_chain(names: &[Vec<u8>]) -> bool {
    names.len() > 1 && names.iter().any(|n| n == b"JPXDecode")
}

/// Sahibi yapıdan çözülmüş dizgeler: dolaylı değerler izlenir (`/Info` değeri, ek dosya adı ya da açıklaması başka bir nesnede durabilir).
fn owned_strings(o: &PdfObject, seen: &mut HashSet<i32>, depth: u8, out: &mut Vec<Vec<u8>>) -> Result<(), CoreError> {
    if depth > 24 {
        return Ok(());
    }
    let resolved;
    let v = if o.is_indirect().map_err(fail)? {
        if !seen.insert(o.as_indirect().map_err(fail)?) {
            return Ok(());
        }
        resolved = o.resolve().map_err(fail)?.ok_or(CoreError::RedactVerifyFailed)?;
        &resolved
    } else {
        o
    };
    if v.is_string().map_err(fail)? {
        out.push(v.as_bytes().map_err(fail)?);
    } else if v.is_dict().map_err(fail)? {
        for i in 0..v.dict_len().map_err(fail)? as i32 {
            let key = v.get_dict_key(i).map_err(fail)?.and_then(|k| k.as_name().ok());
            if matches!(key.as_deref(), Some(b"Parent" | b"P")) {
                continue;
            }
            if let Some(val) = v.get_dict_val(i).map_err(fail)? {
                owned_strings(&val, seen, depth + 1, out)?;
            }
        }
    } else if v.is_array().map_err(fail)? {
        for i in 0..v.len().map_err(fail)? as i32 {
            if let Some(val) = v.get_array(i).map_err(fail)? {
                owned_strings(&val, seen, depth + 1, out)?;
            }
        }
    }
    Ok(())
}

fn owned_hit(o: &PdfObject, every: &[&Needle], tokens: &[&Needle], prefilter: bool) -> Result<bool, CoreError> {
    let mut strings = Vec::new();
    owned_strings(o, &mut HashSet::new(), 0, &mut strings)?;
    Ok(strings.iter().any(|s| candidate_hit(s, every, false, prefilter) || value_tokens_hit(s, tokens)))
}

/// Ek dosya tanımı: `/Type /Filespec` olmasa da `/EF`, `/UF` ya da `/Desc` taşıyan sözlük.
fn is_filespec(o: &PdfObject) -> Result<bool, CoreError> {
    if !o.is_dict().map_err(fail)? {
        return Ok(false);
    }
    for k in ["EF", "UF", "Desc"] {
        if o.get_dict(k).map_err(fail)?.is_some() {
            return Ok(true);
        }
    }
    Ok(name_of(o, "Type")?.is_some_and(|t| t == b"Filespec"))
}

/// Doğrudan (dolaylı olmayan) iç içe sözlük ve dizilerde de ek dosya tanımı arar (ör. katalogdaki `/AF` dizisinin içinde doğrudan sözlük).
fn spec_hit(o: &PdfObject, every: &[&Needle], tokens: &[&Needle], prefilter: bool, depth: u8) -> Result<bool, CoreError> {
    if depth > 24 {
        return Ok(false);
    }
    if o.is_dict().map_err(fail)? {
        if is_filespec(o)? && owned_hit(o, every, tokens, prefilter)? {
            return Ok(true);
        }
        for i in 0..o.dict_len().map_err(fail)? as i32 {
            if let Some(v) = o.get_dict_val(i).map_err(fail)?.filter(|v| !v.is_indirect().unwrap_or(true)) {
                if spec_hit(&v, every, tokens, prefilter, depth + 1)? {
                    return Ok(true);
                }
            }
        }
    } else if o.is_array().map_err(fail)? {
        for i in 0..o.len().map_err(fail)? as i32 {
            if let Some(v) = o.get_array(i).map_err(fail)?.filter(|v| !v.is_indirect().unwrap_or(true)) {
                if spec_hit(&v, every, tokens, prefilter, depth + 1)? {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// Ad ağacındaki anahtarlar (`/Names` dizisinin çift sıralı dizgileri; `/Kids` alt ağaçları dahil).
fn tree_keys(node: &PdfObject, seen: &mut HashSet<i32>, depth: u8, out: &mut Vec<Vec<u8>>) -> Result<(), CoreError> {
    if depth > 24 {
        return Ok(());
    }
    let resolved;
    let v = if node.is_indirect().map_err(fail)? {
        if !seen.insert(node.as_indirect().map_err(fail)?) {
            return Ok(());
        }
        resolved = node.resolve().map_err(fail)?.ok_or(CoreError::RedactVerifyFailed)?;
        &resolved
    } else {
        node
    };
    if !v.is_dict().map_err(fail)? {
        return Ok(());
    }
    if let Some(names) = v.get_dict("Names").map_err(fail)? {
        let names = if names.is_indirect().map_err(fail)? { names.resolve().map_err(fail)?.ok_or(CoreError::RedactVerifyFailed)? } else { names };
        for i in (0..names.len().map_err(fail)? as i32).step_by(2) {
            if let Some(key) = names.get_array(i).map_err(fail)? {
                owned_strings(&key, &mut HashSet::new(), 0, out)?;
            }
        }
    }
    if let Some(kids) = v.get_dict("Kids").map_err(fail)? {
        let kids = if kids.is_indirect().map_err(fail)? { kids.resolve().map_err(fail)?.ok_or(CoreError::RedactVerifyFailed)? } else { kids };
        for i in 0..kids.len().map_err(fail)? as i32 {
            if let Some(k) = kids.get_array(i).map_err(fail)? {
                tree_keys(&k, seen, depth + 1, out)?;
            }
        }
    }
    Ok(())
}

/// MuPDF'in tam çözdüğü süzgeçler (ve saf görsel codec'leri); başkası (bilinmeyen süzgeç) çözülemez, kısmi veri döner.
fn known_filter(n: &[u8]) -> bool {
    matches!(n, b"FlateDecode" | b"Fl" | b"LZWDecode" | b"LZW" | b"ASCIIHexDecode" | b"AHx" | b"ASCII85Decode" | b"A85" | b"RunLengthDecode" | b"RL" | b"Crypt") || is_codec_filter(n)
}

/// `forbidden`: genel taramada aranacak iğneler (sayfada görünenler çıkarılmış), `None`: yalnız sayfa dışı yerler taranır. Sayfa dışı yerler
/// (belge bilgisi, XMP, ek dosya adı ve açıklaması) `every` ile, izinli sayfa cümlesi dahil taranır. `free`: serbest xref yuvaları; dışındaki bir
/// yuva yüklenemiyorsa doğrulama başarısızdır (`None`: yüklenemeyen yuva atlanır, yalnız test girişi). Dönüş: sızıntı var mı.
fn scan_objects(doc: &PdfDocument, forbidden: Option<&[&Needle]>, every: &[&Needle], tokens: &[&Needle], prefilter: bool, clean_metadata: bool, free: Option<&HashSet<i32>>) -> Result<bool, CoreError> {
    let trailer = doc.trailer().map_err(fail)?;
    let info = trailer.get_dict("Info").map_err(fail)?;
    if clean_metadata && info.is_some() {
        return Ok(true);
    }
    if let Some(i) = &info {
        if owned_hit(i, every, tokens, prefilter)? {
            return Ok(true);
        }
    }
    // Katalogdaki bütün ad ağaçlarının (EmbeddedFiles, Dests, JavaScript ...) anahtarları sayfa muafiyeti olmadan taranır.
    if let Some(trees) = doc.catalog().map_err(fail)?.get_dict("Names").map_err(fail)? {
        let trees = if trees.is_indirect().map_err(fail)? { trees.resolve().map_err(fail)?.ok_or(CoreError::RedactVerifyFailed)? } else { trees };
        let mut keys = Vec::new();
        for i in 0..trees.dict_len().map_err(fail)? as i32 {
            if let Some(tree) = trees.get_dict_val(i).map_err(fail)? {
                tree_keys(&tree, &mut HashSet::new(), 0, &mut keys)?;
            }
        }
        if keys.iter().any(|k| candidate_hit(k, every, false, prefilter) || value_tokens_hit(k, tokens)) {
            return Ok(true);
        }
    }
    for x in 1..doc.xref_len().map_err(fail)? as i32 {
        let ind = doc.new_indirect(x, 0).map_err(fail)?;
        let o = match ind.resolve().map_err(fail)? {
            Some(o) if !o.is_null().map_err(fail)? => o,
            _ => {
                if free.is_some_and(|f| !f.contains(&x)) {
                    return Err(CoreError::RedactVerifyFailed);
                }
                continue;
            }
        };
        let xmp = o.is_dict().map_err(fail)? && is_xml_metadata(&o).map_err(fail)?;
        let stream = ind.is_stream().map_err(fail)?;
        if xmp && stream && clean_metadata {
            return Ok(true);
        }
        let spec = is_filespec(&o)?;
        if spec_hit(&o, every, tokens, prefilter, 0)? {
            return Ok(true);
        }
        let set = if xmp || spec { every } else if let Some(set) = forbidden { set } else { continue };
        // Nesne metni (sözlük, dizi, dizgeler) akıştan bağımsız taranır; görsel sözlükleri de.
        if !set.is_empty() && scan(o.to_string().as_bytes(), set, false, false, prefilter) {
            return Ok(true);
        }
        if !stream {
            continue;
        }
        let names = filter_names(&o).map_err(fail)?;
        // Bilinmeyen süzgeç: MuPDF uyarıyla kısmi (ya da boş) veri döndürür; doğrulanamayan akış kabul edilmez. (Kısmi çözümü uyarı geri çağrısıyla
        // değil süzgeç adlarıyla saptarız: yama yapılmış kasa uyarı geri çağrısı sunmuyor.)
        if names.iter().any(|n| !known_filter(n)) {
            return Err(CoreError::RedactVerifyFailed);
        }
        if jpx_chain(&names) {
            return Err(CoreError::RedactUnsupportedImage);
        }
        if xmp && !names.is_empty() {
            return Ok(true);
        }
        // Ham kopyalanan saf görsel codec akışında yalnız ham baytlar taranır; diğer her akışta çözülmüş veri ve (süzgeç varsa) ham akış da.
        // shortcut: ham kopyalanan saf codec akışında (ör. JPEG EOI'den sonra gizlenmiş veri) codec içi çözülmez; yalnız ham baytlar taranır.
        let raw_copied = is_image_stream(&o).map_err(fail)? && names.iter().any(|n| is_codec_filter(n));
        let raw = ind.read_raw_stream().map_err(fail)?;
        if raw_copied {
            if scan(&raw, set, false, xmp, prefilter) {
                return Ok(true);
            }
            continue;
        }
        let decoded = ind.read_stream().map_err(fail)?;
        if (xmp && xmp_tokens_hit(&decoded, tokens)) || scan(&decoded, set, true, xmp, prefilter) || (!names.is_empty() && scan(&raw, set, false, xmp, prefilter)) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Klasik xref tablosundaki serbest yuvalar; tablo okunamazsa `None`.
fn free_slots(file: &[u8]) -> Option<HashSet<i32>> {
    // "startxref" da "xref" ile biter: önünde satır sonu olan son tabloyu ara.
    let at = file.windows(6).rposition(|w| w == b"\nxref\n" || w == b"\nxref\r")?;
    let text = String::from_utf8_lossy(&file[at + 5..]);
    let mut toks = text.split_ascii_whitespace();
    let mut free = HashSet::new();
    while let Some(first) = toks.next() {
        if first == "trailer" {
            return Some(free);
        }
        let (start, count): (i32, i32) = (first.parse().ok()?, toks.next()?.parse().ok()?);
        for k in 0..count {
            let (_, _, kind) = (toks.next()?, toks.next()?, toks.next()?);
            if kind == "f" {
                free.insert(start + k);
            }
        }
    }
    None
}

#[cfg(test)]
pub(crate) fn free_slots_for_test(file: &[u8]) -> Option<HashSet<i32>> {
    free_slots(file)
}

/// Test girişi: dosyanın kendi xref tablosundaki serbest yuvalarla `scan_objects` (yüklenemeyen canlı yuva hata verir).
#[cfg(test)]
pub(crate) fn scan_with_free_for_test(bytes: &[u8]) -> Result<bool, CoreError> {
    let doc = PdfDocument::from_bytes(bytes).map_err(fail)?;
    let free = free_slots(bytes).ok_or(CoreError::RedactVerifyFailed)?;
    scan_objects(&doc, Some(&[]), &[], &[], false, false, Some(&free))
}

/// Dosyanın ham baytları; klasik xref tablosu (konum sayıları metin değildir) çıkarılır.
fn scan_raw(file: &[u8], forbidden: &[&Needle], prefilter: bool) -> bool {
    let table = file.windows(5).rposition(|w| w == b"\nxref").and_then(|s| file[s..].windows(7).position(|w| w == b"trailer").map(|e| (s, s + e)));
    match table {
        Some((s, e)) => scan(&file[..s], forbidden, false, false, prefilter) || scan(&file[e..], forbidden, false, false, prefilter),
        None => scan(file, forbidden, false, false, prefilter),
    }
}

fn titles(items: &[mupdf::Outline], out: &mut Vec<String>) {
    for o in items {
        out.push(o.title.clone());
        titles(&o.down, out);
    }
}

/// Test girişi: `needles`'in (en az 4 karakterlik olanlar) yazılan dosyanın herhangi bir yerinde, ham baytlarda ya da açılmış akışlarda
/// bulunup bulunmadığı. Hepsi yasak sayılır (izinli yok).
#[cfg(test)]
pub(crate) fn file_leaks(bytes: &[u8], password: Option<&str>, needles: &[&str], prefilter: bool) -> Result<bool, CoreError> {
    let mut doc = PdfDocument::from_bytes(bytes).map_err(fail)?;
    if doc.needs_password().map_err(fail)? && !password.is_some_and(|p| doc.authenticate(p).unwrap_or(false)) {
        return Err(CoreError::RedactVerifyFailed);
    }
    let all = needles_of(needles.iter().map(|s| s.to_string()));
    let long: Vec<&Needle> = all.iter().filter(|n| n.long).collect();
    Ok(scan_raw(bytes, &long, prefilter) || scan_objects(&doc, Some(&long), &long, &[], prefilter, false, None)?)
}

// ---------------------------------------------------------------- sayfa metni
fn page_string(doc: &mupdf::Document, i: i32, annots: bool) -> Result<String, CoreError> {
    let page = doc.load_page(i).map_err(fail)?;
    let text = if annots { page.to_text_page(TextPageFlags::empty()) } else { page.to_display_list(false).and_then(|l| l.to_text_page(TextPageFlags::empty())) };
    text.and_then(|t| t.to_text()).map_err(fail)
}

fn count(hay: &str, needle: &str) -> usize {
    if needle.is_empty() {
        0
    } else {
        hay.matches(needle).count()
    }
}

/// Katlanmış sayfa metninde iğnenin (Türkçe ya da düz katlamayla; büyük olan) sayısı.
fn occurrences(page: &Folded, n: &Needle) -> usize {
    count(&page.tr, &n.tr).max(count(&page.plain, &n.plain))
}

pub(crate) fn increases_occurrences(old: &str, new: &str, needle: &str) -> bool {
    Needle::new(needle).is_some_and(|n| occurrences(&folded(new), &n) > occurrences(&folded(old), &n))
}

/// Türkçe ve düz katlamayla sayfa metni.
struct Folded {
    tr: String,
    plain: String,
}

fn folded(text: &str) -> Folded {
    Folded { tr: fold_str(text, true), plain: fold_str(text, false) }
}

/// Sil'in `left` sayımı için: sayfa metninde (açıklamalar dahil) her dizginin katlamalı sayısı; doğrulama aynı sayımı kullanır.
pub(crate) fn folded_count(doc: &mupdf::Document, page: i32, texts: &[&str]) -> Result<Vec<usize>, CoreError> {
    let f = folded(&page_string(doc, page, true)?);
    Ok(texts.iter().map(|t| Needle::new(t).map_or(0, |n| occurrences(&f, &n))).collect())
}

fn record_needles<'a>(records: impl Iterator<Item = &'a Applied>) -> Vec<Needle> {
    needles_of(records.flat_map(|a| a.removed.iter().cloned().chain(a.left.iter().map(|(t, _)| t.clone()))))
}

pub(crate) fn check_accessibility(src: &PdfDocument, page: i32, out: &PdfDocument, index: i32, flattened: bool) -> Result<(), CoreError> {
    for structure in [false, true] {
        let actual = out.accessibility_keys(index, structure).map_err(fail)?;
        if structure && actual.is_empty() {
            continue;
        }
        let expected = src.accessibility_keys(page, structure).map_err(fail)?;
        let same = actual == expected || (flattened && actual.starts_with(&expected));
        if !same {
            return Err(CoreError::RedactVerifyFailed);
        }
    }
    Ok(())
}

/// Silme sırasında harf silinen etiketli parçalar (kayıtta `touched`) yeniden açılan dosyada `/ActualText`, `/Alt`, `/E`, `/T`
/// taşımamalı. Bellekteki kopyayla karşılaştırmaz: C yaması bir yolu kaçırsa bile yakalanır. Yapı öğeleri yalnız sayfa düzeyinde
/// (sayfanın kendi `/StructParents` anahtarı) denetlenir; Form'larınkini `check_accessibility`nin anahtar maskesi tutar.
pub(crate) fn check_touched_spans(src: &PdfDocument, page: i32, out: &PdfDocument, index: i32, touched: &[i32]) -> Result<(), CoreError> {
    let key = src.find_page(page).and_then(|p| p.get_dict("StructParents")).map_err(fail)?.map(|k| k.as_int()).transpose().map_err(fail)?;
    let items: Vec<i32> = touched.as_chunks::<3>().0.iter().filter(|t| t[0] == 0 || Some(t[1]) == key).flatten().copied().collect();
    if !items.is_empty() && out.touched_spans_keep_keys(index, &items).map_err(fail)? {
        return Err(CoreError::RedactVerifyFailed);
    }
    Ok(())
}

/// Yazılan geçici dosyayı doğrular. `off_page`: kayıtta çıkarılan sayfaların yalnız sayfa dışı yerlerde aranacak kayıtları.
/// Her başarısızlık `RedactVerifyFailed` (JPX zinciri: `RedactUnsupportedImage`) olur.
fn content_lines(doc: &Document, page: u32, rotation: i32) -> Result<Vec<TextLine>, CoreError> {
    let b = doc.inner.load_page(page as i32).and_then(|p| p.bounds()).map_err(fail)?;
    let size = SizePt { width: b.width(), height: b.height() };
    let back = (360 - rotation.rem_euclid(360)) as u16 % 360;
    doc.page_text_with_flags(page, size, back, false, TextPageFlags::IGNORE_ACTUALTEXT).map_err(fail)
}

fn check_area_lines(lines: &[TextLine], record: &Applied, pdf: &PdfDocument, page: i32, rotation: i32) -> Result<(), CoreError> {
    if letter_in_rects(lines, &record.rects) || text_only_letter_in_rects(lines, &record.text_only_rects)
        || painted_left(pdf, page, rotation.rem_euclid(360) as u16, record).map_err(fail)?.is_some()
    {
        return Err(CoreError::RedactVerifyFailed);
    }
    Ok(())
}

pub(crate) fn check_areas(req: &WriteRequest, pdf: &PdfDocument, rotations: &[i32]) -> Result<(), CoreError> {
    let Some(records) = &req.redactions else { return Ok(()) };
    let areas: HashMap<_, _> = records.iter().filter(|a| !a.rects.is_empty() || !a.text_only_rects.is_empty()).map(|a| (a.page, a)).collect();
    let doc = Document { inner: mupdf::Document::clone(pdf), pages: req.pages.len() as u32 };
    for (i, page) in req.pages.iter().enumerate() {
        if let Some(record) = areas.get(&(page.source, page.page)) {
            check_area_lines(&content_lines(&doc, i as u32, rotations[i])?, record, pdf, i as i32, rotations[i])?;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn check(ws: &Workspace, req: &WriteRequest, tmp: &Path, out: &PdfDocument, geometry: Option<&PdfDocument>, rotations: &[i32], off_page: &[Applied], areas_checked: bool) -> Result<(), CoreError> {
    let records: &[Applied] = req.redactions.as_deref().map(Vec::as_slice).unwrap_or_default();
    let by_page: HashMap<(u32, u32), &Applied> = records.iter().map(|a| (a.page, a)).collect();
    let needles = record_needles(records.iter());
    let index: HashMap<String, usize> = needles.iter().enumerate().map(|(i, n)| (n.tr.clone(), i)).collect();
    let n_pages = out.page_count().map_err(fail)?;
    if n_pages as usize != req.pages.len() {
        return Err(CoreError::RedactVerifyFailed);
    }
    let doc = Document { inner: mupdf::Document::clone(out), pages: n_pages as u32 };
    let painted_in = geometry.unwrap_or(out);
    let geometry = geometry.map(|pdf| Document { inner: mupdf::Document::clone(pdf), pages: n_pages as u32 });

    // 1, 2 ve 5: sayfa sayfa. `total`: iğnenin bütün çıktı sayfalarındaki (açıklamalar dahil) sayısı.
    let mut total = vec![0usize; needles.len()];
    for (i, pr) in req.pages.iter().enumerate().filter(|_| !records.is_empty()) {
        let with_annots = folded(&page_string(out, i as i32, true)?);
        for (t, n) in total.iter_mut().zip(&needles) {
            *t += occurrences(&with_annots, n);
        }
        let Some(record) = by_page.get(&(pr.source, pr.page)) else { continue };
        let without = folded(&page_string(out, i as i32, false)?);
        let src = &ws.sources[pr.source as usize];
        let source_pdf = PdfDocument::try_from(src.doc.inner.clone()).map_err(fail)?;
        check_accessibility(&source_pdf, pr.page as i32, out, i as i32, req.flatten)?;
        check_touched_spans(&source_pdf, pr.page as i32, out, i as i32, &record.touched)?;
        for (text, left) in &record.left {
            let Some(n) = index.get(&fold_str(text, true)).map(|&i| &needles[i]) else { continue };
            let left = *left as usize;
            // 1. Arama: MuPDF aramasının ve Türkçe katlamalı sayımın sonucu kayıttaki sayıyı (silinmiş kopyadaki işaretlenmemiş yerler) aşamaz.
            // shortcut: her (sayfa, dizgi) için metin sayfası yeniden kurulur; çok sayıda dizgisi olan büyük belgede yavaşlarsa sayfa başına bir kez kurulur.
            if doc.search_page(i as u32, text, usize::MAX).map_err(fail)?.len() > left || occurrences(&with_annots, n) > left {
                return Err(CoreError::RedactVerifyFailed);
            }
            // 2. Metin çıkarma (açıklamasız).
            if occurrences(&without, n) > left {
                return Err(CoreError::RedactVerifyFailed);
            }
        }
        // 5. Kalan harflerin yeri.
        if !record.kept.is_empty() || !record.rects.is_empty() || !record.text_only_rects.is_empty() {
            let lines = content_lines(geometry.as_ref().unwrap_or(&doc), i as u32, rotations[i])?;
            if !areas_checked {
                check_area_lines(&lines, record, painted_in, i as i32, rotations[i])?;
            }
            let missing = unmatched_kept(&lines, &record.kept);
            if !missing.is_empty() {
                // Silmeden önce sayfa içeriğinde olmayan harfler (kalan açıklama ve alan görünümleri) bu sayfanın içeriğinden beklenmez.
                let (copy_lines, _) = frame_lines_with(&src.doc, src.sizes[pr.page as usize], pr.page, false).map_err(fail)?;
                let owned: Vec<_> = missing.into_iter().cloned().collect();
                let content_only = unmatched_kept(&copy_lines, &owned);
                if content_only.len() < owned.len() {
                    return Err(CoreError::RedactVerifyFailed);
                }
            }
        }
    }

    // 3, 4 ve sayfa dışı yerler. Sayfalarda başka yerde duran aynı metin (karar 1) ham bayt ve akış aramasında izinlidir.
    let forbidden: Vec<&Needle> = needles.iter().zip(total).filter(|(n, count)| n.long && *count == 0).map(|(n, _)| n).collect();
    let expanded;
    let off_page_needles = if off_page.is_empty() { &needles } else {
        expanded = record_needles(records.iter().chain(off_page));
        &expanded
    };
    // Sözcükler yalnız çözülmüş sayfa dışı değerlerde ve bütün sözcük olarak aranır. Sayfada görünmeleri burada muafiyet sağlamaz.
    let long: Vec<&Needle> = off_page_needles.iter().filter(|n| n.long).collect();
    let word_needles = needles_of(records.iter().chain(off_page).flat_map(|a| &a.removed).flat_map(|t| word_tokens(t)).filter(|t| t.chars().count() >= MIN_RAW_CHARS));
    let words: Vec<&Needle> = word_needles.iter().collect();
    let raw = std::fs::read(tmp).map_err(fail)?;
    let free = free_slots(&raw).ok_or(CoreError::RedactVerifyFailed)?;
    let scan_streams = (!records.is_empty()).then_some(forbidden.as_slice());
    if scan_raw(&raw, &forbidden, true) || scan_objects(out, scan_streams, &long, &words, true, req.clean_metadata, Some(&free))? {
        return Err(CoreError::RedactVerifyFailed);
    }
    // Yer imi başlıkları (çözülmüş, izinsiz); okunamayan yer imi ağacı başarısızlıktır.
    let mut titles_found = Vec::new();
    titles(&out.outlines().map_err(fail)?, &mut titles_found);
    if titles_found.iter().any(|t| view_hits(t, &long, false) || tokens_hit(t, &words)) {
        return Err(CoreError::RedactVerifyFailed);
    }
    Ok(())
}

