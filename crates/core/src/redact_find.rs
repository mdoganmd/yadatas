//! Silme için arama: Türkçe katlamalı metin ve dört kalıp (TC kimlik no, IBAN, telefon, e-posta). Kalıplar elle yazılır (regex yok).
use crate::text::{RectPt, TextLine};
use crate::workspace::{rotated, Workspace};
use crate::{CoreError, QuadPt};

/// `max_hits` varsayılanı.
pub const FIND_MAX_HITS: usize = 1000;

#[derive(Clone, Debug, PartialEq)]
pub enum FindQuery {
    Text(String),
    Tckn,
    Iban,
    Phone,
    Email,
}

/// `page`: liste sırası; `rects`: ekran uzayı, satır başına bir kutu (`DraftOp::Add` ile aynı uzay; her kutu en az 1 pt).
/// `text` içeriktir: günlüğe yazılmaz.
#[derive(Clone, PartialEq)]
pub struct FindHit {
    pub page: u32,
    pub text: String,
    pub rects: Vec<RectPt>,
}

/// `no_text_pages`: metni olmayan (taranmış) sayfalar; `failed_pages`: metni çıkarılamayan sayfalar (aranamadı);
/// ikisi de liste sırası. `truncated`: `max_hits` aşıldı, sonuç eksik. `hidden_hits`: görünen sayfanın dışında kalan (kırpılmış
/// sayfa) ve bu yüzden `hits`'e girmeyen, işaretlenemeyen eşleşmeler.
#[derive(Clone, Default, PartialEq)]
pub struct FindResult {
    pub hits: Vec<FindHit>,
    pub no_text_pages: Vec<u32>,
    pub failed_pages: Vec<u32>,
    pub truncated: bool,
    pub hidden_hits: u32,
}

impl std::fmt::Debug for FindHit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FindHit").field("page", &self.page).field("rects", &self.rects.len()).finish()
    }
}
impl std::fmt::Debug for FindResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FindResult")
            .field("hits", &self.hits.len())
            .field("no_text_pages", &self.no_text_pages)
            .field("failed_pages", &self.failed_pages)
            .field("truncated", &self.truncated)
            .field("hidden_hits", &self.hidden_hits)
            .finish()
    }
}

/// Katlanmış dizgi; `start`/`end`: her katlanmış karakterin özgün dizindeki ilk ve (katlamanın yuttuğu karakterler dahil) son+1 yeri.
struct Folded {
    text: Vec<char>,
    start: Vec<usize>,
    end: Vec<usize>,
}

/// Kanonik birleştirme (yalnız Türkçe'de sık geçen Latin dizileri): taban harf + birleşik işaret → tek harf.
fn compose_pair(base: char, mark: char) -> Option<char> {
    Some(match (mark, base) {
        ('\u{307}', 'I') => '\u{130}',
        ('\u{327}', 'c') => 'ç',
        ('\u{327}', 'C') => 'Ç',
        ('\u{327}', 's') => 'ş',
        ('\u{327}', 'S') => 'Ş',
        ('\u{306}', 'g') => 'ğ',
        ('\u{306}', 'G') => 'Ğ',
        ('\u{308}', 'o') => 'ö',
        ('\u{308}', 'O') => 'Ö',
        ('\u{308}', 'u') => 'ü',
        ('\u{308}', 'U') => 'Ü',
        ('\u{302}', 'a') => 'â',
        ('\u{302}', 'A') => 'Â',
        ('\u{302}', 'i') => 'î',
        ('\u{302}', 'I') => 'Î',
        ('\u{302}', 'u') => 'û',
        ('\u{302}', 'U') => 'Û',
        _ => return None,
    })
}

/// Türkçe katlama: önce kanonik birleştirme, sonra `I` → `ı`, `İ` → `i`, `i` + U+0307 → `i`, bağlaçlar (ﬁ gibi)
/// çıkarmadaki gibi açılır, boşluk dizisi tek boşluk.
fn fold(text: &[char]) -> Folded {
    // Birleştirilmiş karakterler ve özgün dizindeki [başlangıç, son+1) aralıkları.
    let (mut chars, mut span): (Vec<char>, Vec<(usize, usize)>) = (Vec::with_capacity(text.len()), Vec::new());
    for (i, &c) in text.iter().enumerate() {
        match chars.last().and_then(|&b| compose_pair(b, c)) {
            Some(composed) => {
                *chars.last_mut().unwrap() = composed;
                span.last_mut().unwrap().1 = i + 1;
            }
            None => {
                chars.push(c);
                span.push((i, i + 1));
            }
        }
    }
    let mut f = Folded { text: Vec::with_capacity(chars.len()), start: Vec::new(), end: Vec::new() };
    let push = |f: &mut Folded, c: char, (s, e): (usize, usize)| {
        f.text.push(c);
        f.start.push(s);
        f.end.push(e);
    };
    for (&c, &sp) in chars.iter().zip(&span) {
        if c.is_whitespace() {
            match f.text.last() {
                Some(' ') => *f.end.last_mut().unwrap() = sp.1,
                _ => push(&mut f, ' ', sp),
            }
        } else if c == '\u{307}' && f.text.last() == Some(&'i') {
            *f.end.last_mut().unwrap() = sp.1;
        } else if c == 'I' {
            push(&mut f, 'ı', sp);
        } else if c == '\u{130}' {
            push(&mut f, 'i', sp);
        } else if let Some(lig) = ligature(c) {
            lig.chars().for_each(|l| push(&mut f, l, sp));
        } else {
            c.to_lowercase().for_each(|l| push(&mut f, l, sp));
        }
    }
    f
}

/// Dizgiyi Türkçe katlar (`turkish`) ya da düz küçük harfe çevirip aynı biçimde sadeleştirir (kanonik birleştirme, bağlaçlar, tek boşluk).
pub(crate) fn fold_str(s: &str, turkish: bool) -> String {
    let chars: Vec<char> = if turkish { s.chars().collect() } else { s.to_lowercase().chars().collect() };
    fold(&chars).text.into_iter().collect()
}

/// Sözcükler: önce kanonik birleştirme (ayrışık "İ" tek harf olur), sonra harf/rakam/birleşik işaret dizilerine bölme.
pub(crate) fn word_tokens(s: &str) -> Vec<String> {
    let mut composed: Vec<char> = Vec::with_capacity(s.len());
    for c in s.chars() {
        match composed.last().and_then(|&b| compose_pair(b, c)) {
            Some(x) => *composed.last_mut().unwrap() = x,
            None => composed.push(c),
        }
    }
    composed.split(|&c| !(c.is_alphanumeric() || ('\u{300}'..='\u{36F}').contains(&c))).filter(|t| !t.is_empty()).map(|t| t.iter().collect()).collect()
}

fn ligature(c: char) -> Option<&'static str> {
    Some(match c {
        '\u{FB00}' => "ff",
        '\u{FB01}' => "fi",
        '\u{FB02}' => "fl",
        '\u{FB03}' => "ffi",
        '\u{FB04}' => "ffl",
        '\u{FB05}' | '\u{FB06}' => "st",
        _ => return None,
    })
}

/// E-posta için yalnız ASCII büyük/küçük harf katlaması (Türkçe katlama yok: `BILGI@EXAMPLE.COM` eşleşmeli).
fn fold_ascii(text: &[char]) -> Folded {
    Folded { text: text.iter().map(|c| c.to_ascii_lowercase()).collect(), start: (0..text.len()).collect(), end: (1..=text.len()).collect() }
}

fn word(c: Option<&char>) -> bool {
    // Birleşik işaretler bitişik sözcüğün parçasıdır.
    c.is_some_and(|c| c.is_alphanumeric() || ('\u{300}'..='\u{36F}').contains(c))
}

/// Sözcük sınırı: eşleşmeden önceki ve sonraki karakter harf ya da rakam değil.
fn bounded(t: &[char], start: usize, end: usize) -> bool {
    !word(start.checked_sub(1).and_then(|i| t.get(i))) && !word(t.get(end))
}

/// `n` karakter; `group` 1 ise her karakterden önce, `group` > 1 ise her `group`. karakterden önce tek boşluk olabilir.
fn take(t: &[char], mut i: usize, n: usize, group: usize, pred: impl Fn(usize, char) -> bool) -> Option<(Vec<char>, usize)> {
    let mut v = Vec::with_capacity(n);
    for k in 0..n {
        if k > 0 && (group == 1 || (group > 1 && k % group == 0)) && t.get(i) == Some(&' ') {
            i += 1;
        }
        let c = *t.get(i)?;
        if !pred(k, c) {
            return None;
        }
        v.push(c);
        i += 1;
    }
    Some((v, i))
}

fn tckn_ok(d: &[u32]) -> bool {
    let odd: u32 = [0, 2, 4, 6, 8].iter().map(|&i| d[i]).sum();
    let even: u32 = [1, 3, 5, 7].iter().map(|&i| d[i]).sum();
    d[0] != 0 && (odd * 7 + 9 * even) % 10 == d[9] && d[..10].iter().sum::<u32>() % 10 == d[10]
}

fn iban_ok(c: &[char]) -> bool {
    // ISO 13616: ilk dört karakter sona alınır, harfler 10..35 olur, mod 97 = 1.
    let mut rem = 0u32;
    for &ch in c[4..].iter().chain(&c[..4]) {
        let v = ch.to_digit(36).unwrap();
        rem = if v >= 10 { (rem * 100 + v) % 97 } else { (rem * 10 + v) % 97 };
    }
    rem == 1
}

/// 10 hane (ilk hane 2-5); alan kodu ya parantezsiz ya da dengeli `( 312 )` biçiminde. Dönüş: bitiş.
fn phone_digits(t: &[char], mut i: usize) -> Option<usize> {
    let sep = |c: Option<&char>| matches!(c, Some(' ' | '-' | '.'));
    let space = |i: &mut usize| {
        if t.get(*i) == Some(&' ') {
            *i += 1;
        }
    };
    let mut paren = t.get(i) == Some(&'(');
    if paren {
        i += 1;
        space(&mut i);
        // `(0312) 555 ...`: alan kodundan önceki 0 parantezin içinde olabilir.
        if t.get(i) == Some(&'0') {
            i += 1;
        }
    }
    for n in 0..10 {
        match t.get(i) {
            Some(c) if c.is_ascii_digit() && (n > 0 || ('2'..='5').contains(c)) => i += 1,
            _ => return None,
        }
        if paren && n == 2 {
            space(&mut i);
            if t.get(i) != Some(&')') {
                return None;
            }
            i += 1;
            paren = false;
        }
        // Parantez içinde ayırıcı yok.
        if n < 9 && !paren && sep(t.get(i)) && t.get(i + 1).is_some_and(|c| c.is_ascii_digit()) {
            i += 1;
        }
    }
    Some(i)
}

/// Önek (`+90`, `0`, yok) + 10 hane; `s` sözcük sınırıdır, bitiş sınırı denetlenmez.
fn phone_number(t: &[char], s: usize) -> Option<usize> {
    let prefixes: [&[char]; 3] = [&['+', '9', '0'], &['0'], &[]];
    for p in prefixes {
        if t.len() < s + p.len() || t[s..s + p.len()] != *p {
            continue;
        }
        let mut i = s + p.len();
        if !p.is_empty() && matches!(t.get(i), Some(' ' | '-' | '.')) {
            i += 1;
        }
        if let Some(e) = phone_digits(t, i) {
            return Some(e);
        }
    }
    None
}

fn phone_at(t: &[char], s: usize) -> Option<usize> {
    let space = |i: usize| i + usize::from(t.get(i) == Some(&' '));
    let end = if t[s] == '(' {
        // Alan kodu parantezi (`(312) 555 ...`) ya da tam numarayı saran denk parantez (`(0532 418 72 90)`).
        phone_number(t, s).or_else(|| {
            let e = space(phone_number(t, space(s + 1))?);
            (t.get(e) == Some(&')')).then_some(e + 1)
        })
    } else if s > 0 && (t[s - 1] == '(' || (s > 1 && t[s - 1] == ' ' && t[s - 2] == '(')) {
        // Açılmış ama kapanmamış parantezin içinden başlayan eşleşme yok.
        None
    } else {
        phone_number(t, s)
    };
    end.filter(|&e| bounded(t, s, e))
}

fn email_scan(t: &[char], limit: usize) -> Vec<(usize, usize)> {
    let local = |c: char| c.is_ascii_alphanumeric() || "._%+-".contains(c);
    let (mut out, mut floor) = (Vec::new(), 0);
    for at in (0..t.len()).filter(|&i| t[i] == '@') {
        if out.len() >= limit {
            break;
        }
        let mut s = at;
        while s > floor && local(t[s - 1]) {
            s -= 1;
        }
        let mut e = at + 1;
        while e < t.len() && (t[e].is_ascii_alphanumeric() || t[e] == '-' || t[e] == '.') {
            e += 1;
        }
        while e > at + 1 && t[e - 1] == '.' {
            e -= 1;
        }
        let domain: String = t[at + 1..e].iter().collect();
        let ext = domain.rsplit('.').next().unwrap_or("");
        let ok = s < at && domain.contains('.') && !domain.contains("..") && !domain.starts_with(['.', '-']) && ext.len() >= 2 && ext.chars().all(|c| c.is_ascii_alphabetic());
        if ok && bounded(t, s, e) {
            out.push((s, e));
            floor = e;
        }
    }
    out
}

/// Doğrusal (KMP) alt dizi araması, örtüşmesiz.
fn text_scan(t: &[char], n: &[char], limit: usize) -> Vec<(usize, usize)> {
    let mut fail = vec![0usize; n.len()];
    for i in 1..n.len() {
        let mut k = fail[i - 1];
        while k > 0 && n[i] != n[k] {
            k = fail[k - 1];
        }
        fail[i] = k + usize::from(n[i] == n[k]);
    }
    let (mut out, mut k) = (Vec::new(), 0);
    for (i, &c) in t.iter().enumerate() {
        while k > 0 && c != n[k] {
            k = fail[k - 1];
        }
        k += usize::from(c == n[k]);
        if k == n.len() {
            out.push((i + 1 - k, i + 1));
            k = 0;
            if out.len() >= limit {
                break;
            }
        }
    }
    out
}

fn number_scan(q: &FindQuery, t: &[char], limit: usize) -> Vec<(usize, usize)> {
    let (mut out, mut i) = (Vec::new(), 0);
    while i < t.len() && out.len() < limit {
        let end = if word(i.checked_sub(1).and_then(|p| t.get(p))) {
            None
        } else {
            match q {
                FindQuery::Tckn => take(t, i, 11, 1, |_, c| c.is_ascii_digit())
                    .filter(|(v, e)| bounded(t, i, *e) && tckn_ok(&v.iter().map(|c| c.to_digit(10).unwrap()).collect::<Vec<_>>()))
                    .map(|(_, e)| e),
                FindQuery::Iban => take(t, i, 26, 4, |k, c| if k < 2 { "tr".contains(c) } else { c.is_ascii_digit() })
                    .filter(|(v, e)| v[0] == 't' && v[1] == 'r' && bounded(t, i, *e) && iban_ok(v))
                    .map(|(_, e)| e),
                _ => phone_at(t, i),
            }
        };
        match end {
            Some(e) => {
                out.push((i, e));
                i = e;
            }
            None => i += 1,
        }
    }
    out
}

/// Özgün dizindeki yarı açık aralıklar; en çok `limit` tane.
fn matches(q: &FindQuery, text: &[char], limit: usize) -> Vec<(usize, usize)> {
    let f = if *q == FindQuery::Email { fold_ascii(text) } else { fold(text) };
    let found = match q {
        FindQuery::Text(needle) => {
            let nc: Vec<char> = needle.chars().collect();
            let n: String = fold(&nc).text.into_iter().collect();
            let n: Vec<char> = n.trim().chars().collect();
            if n.is_empty() {
                Vec::new()
            } else {
                text_scan(&f.text, &n, limit)
            }
        }
        FindQuery::Email => email_scan(&f.text, limit),
        _ => number_scan(q, &f.text, limit),
    };
    found.into_iter().map(|(s, e)| (f.start[s], f.end[e - 1])).collect()
}

/// En az 1 pt: `DraftOp::Add` daha küçüğünü reddeder, tek bir sorunlu eşleşme toplu işaretlemeyi bozmamalı.
fn bbox(quads: &[&QuadPt]) -> RectPt {
    let pts = quads.iter().flat_map(|q| [q.ul, q.ur, q.ll, q.lr]);
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for p in pts {
        (x0, y0, x1, y1) = (x0.min(p.x), y0.min(p.y), x1.max(p.x), y1.max(p.y));
    }
    let grow = |a: f32, b: f32| if b - a < 1. { ((a + b) / 2. - 0.5, 1.) } else { (a, b - a) };
    let ((x, w), (y, h)) = (grow(x0, x1), grow(y0, y1));
    RectPt { x, y, w, h }
}

/// Görünen sayfaya (`view`) kırpılmış kutu; görünen alanı 1 pt'ten küçükse yok (`DraftOp::Add` kabul etmez).
fn clip(r: RectPt, view: crate::SizePt) -> Option<RectPt> {
    let (x0, y0) = (r.x.max(0.), r.y.max(0.));
    let (x1, y1) = ((r.x + r.w).min(view.width), (r.y + r.h).min(view.height));
    (x1 - x0 >= 1. && y1 - y0 >= 1.).then_some(RectPt { x: x0, y: y0, w: x1 - x0, h: y1 - y0 })
}

/// Eşleşen karakterlerin satır başına bir kutusu, sayfaya kırpılmış.
/// Dönüş: kutular ve bir satırın sayfa dışında kalıp kalmadığı.
fn hit_rects(at: &[Option<(usize, &QuadPt)>], view: crate::SizePt) -> (Vec<RectPt>, bool) {
    let mut rects = Vec::new();
    let mut lines: Vec<(usize, Vec<&QuadPt>)> = Vec::new();
    for (l, quad) in at.iter().flatten() {
        match lines.last_mut() {
            Some((last, quads)) if last == l => quads.push(quad),
            _ => lines.push((*l, vec![quad])),
        }
    }
    for (_, quads) in &lines {
        rects.extend(clip(bbox(quads), view));
    }
    let cut = rects.len() < lines.len();
    (rects, cut)
}

fn degenerate(q: &QuadPt) -> bool {
    let w = ((q.ur.x - q.ul.x).powi(2) + (q.ur.y - q.ul.y).powi(2)).sqrt();
    let h = ((q.ll.x - q.ul.x).powi(2) + (q.ll.y - q.ul.y).powi(2)).sqrt();
    w < 0.01 || h < 0.01
}

type TextPosition<'a> = Option<(usize, &'a QuadPt)>;

fn text_with_positions(lines: &[TextLine]) -> (Vec<char>, Vec<TextPosition<'_>>) {
    let (mut text, mut at) = (Vec::new(), Vec::new());
    for (li, line) in lines.iter().enumerate() {
        if li > 0 {
            text.push(' ');
            at.push(None);
        }
        // Bağ açılımının sıfır genişlikli harfi, onu çizen harfin kutusunu kullanır.
        let mut owner = None;
        for ch in &line.chars {
            let quad = if degenerate(&ch.quad) {
                owner.unwrap_or(&ch.quad)
            } else {
                owner = Some(&ch.quad);
                &ch.quad
            };
            text.push(ch.c);
            at.push(Some((li, quad)));
        }
    }
    (text, at)
}

pub(crate) fn search_turkish<'a>(
    needle: &str, lines: &'a [TextLine], view: crate::SizePt, limit: usize,
) -> impl Iterator<Item = Vec<RectPt>> + 'a {
    let (text, positions) = text_with_positions(lines);
    matches(&FindQuery::Text(needle.into()), &text, limit).into_iter()
        .map(move |(s, e)| hit_rects(&positions[s..e], view).0)
        .filter(|rects| !rects.is_empty())
}

impl Workspace {
    /// Aranan metin ve kalıplar ekran uzayında. `max_hits` aşılırsa sonuç kesilir ve `truncated` olur; sayfa kapsamı
    /// (`no_text_pages`, `failed_pages`) yine de bütün sayfalar için tamamlanır. Satır sonu bir boşluk sayılır.
    pub fn find(&self, q: FindQuery, max_hits: usize) -> Result<FindResult, CoreError> {
        self.find_with(q, max_hits, |page| self.page_text(page))
    }

    /// `text_of`: liste sırasına göre sayfa metni (testlerde çıkarma hatası üretmek için).
    fn find_with(&self, q: FindQuery, max_hits: usize, text_of: impl Fn(u32) -> Result<Vec<crate::text::TextLine>, CoreError>) -> Result<FindResult, CoreError> {
        let mut result = FindResult::default();
        for page in 0..self.list.len() {
            let lines = match text_of(page as u32) {
                Ok(lines) => lines,
                Err(_) => {
                    result.failed_pages.push(page as u32);
                    continue;
                }
            };
            if lines.is_empty() {
                result.no_text_pages.push(page as u32);
                continue;
            }
            if result.hits.len() > max_hits {
                continue;
            }
            // Görünen sayfa çerçevesi (`DraftOp::Add`'in kullandığı ile aynı).
            let view = self.page_ref(page as u32).and_then(|r| self.frame(r)).map(|(size, total)| rotated(size, total))?;
            let (text, at) = text_with_positions(&lines);
            // Sayfa dışında kalan eşleşmeler görünür olanların yerini almamalı: yeterli görünür eşleşme çıkana ya da
            // eşleşmeler bitene kadar sınır büyütülür.
            let need = max_hits.saturating_add(1) - result.hits.len();
            let mut limit = need;
            let (visible, hidden) = loop {
                let found = matches(&q, &text, limit);
                let (mut visible, mut hidden) = (Vec::new(), 0u32);
                for &(s, e) in &found {
                    let (rects, cut) = hit_rects(&at[s..e], view);
                    hidden += u32::from(cut);
                    if !rects.is_empty() {
                        visible.push(FindHit { page: page as u32, text: text[s..e].iter().collect(), rects });
                    }
                }
                if visible.len() >= need || found.len() < limit {
                    break (visible, hidden);
                }
                limit = limit.saturating_mul(2);
            };
            result.hits.extend(visible);
            result.hidden_hits += hidden;
        }
        if result.hits.len() > max_hits {
            result.hits.truncate(max_hits);
            result.truncated = true;
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drafts::{DraftOp, Fill};
    use std::path::{Path, PathBuf};

    const TC_OK: &str = "28491057310";
    const IBAN_OK: &str = "TR330006100519786457841326";

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures").join(name)
    }

    fn open(name: &str) -> Workspace {
        Workspace::open(fixture(name), None).unwrap()
    }

    /// Düz dizgide eşleşen parçalar.
    fn found(q: FindQuery, text: &str) -> Vec<String> {
        let t: Vec<char> = text.chars().collect();
        matches(&q, &t, usize::MAX).into_iter().map(|(s, e)| t[s..e].iter().collect()).collect()
    }

    /// Küçük PDF: `objs` 1. nesneden başlar (1 katalog, 2 sayfalar); xref doğru yazılır. Dönüş: geçici dosya yolu.
    fn mkpdf(name: &str, objs: &[Vec<u8>]) -> PathBuf {
        let mut out = b"%PDF-1.4
".to_vec();
        let mut offsets = Vec::new();
        for (i, o) in objs.iter().enumerate() {
            offsets.push(out.len());
            out.extend(format!("{} 0 obj
", i + 1).bytes());
            out.extend(o);
            out.extend(b"
endobj
");
        }
        let xref = out.len();
        out.extend(format!("xref
0 {}
0000000000 65535 f 
", objs.len() + 1).bytes());
        for o in offsets {
            out.extend(format!("{o:010} 00000 n 
").bytes());
        }
        out.extend(format!("trailer
<< /Size {} /Root 1 0 R >>
startxref
{xref}
%%EOF
", objs.len() + 1).bytes());
        let path = std::env::temp_dir().join(format!("redact_find_{}_{name}.pdf", std::process::id()));
        std::fs::write(&path, out).unwrap();
        path
    }

    fn stream(dict: &str, data: &[u8]) -> Vec<u8> {
        let mut v = format!("<< {dict} /Length {} >>
stream
", data.len()).into_bytes();
        v.extend(data);
        v.extend(b"
endstream");
        v
    }

    const FONT: &str = "/Resources << /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding << /Type /Encoding /BaseEncoding /WinAnsiEncoding /Differences [1 /fi] >> >> >> >>";

    /// Sayfa 1: `text` (kod 1 = fi bağı); isteğe bağlı sayfa 2: yalnız küçük bir görsel.
    fn two_page(name: &str, text: &str, image_page: bool) -> PathBuf {
        let kids = if image_page { "3 0 R 4 0 R" } else { "3 0 R" };
        let mut objs = vec![
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            format!("<< /Type /Pages /Kids [{kids}] /Count {} >>", 1 + usize::from(image_page)).into_bytes(),
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Contents 5 0 R {FONT} >>").into_bytes(),
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Contents 7 0 R /Resources << /XObject << /Im 6 0 R >> >> >>".to_vec(),
            stream("", format!("BT /F1 14 Tf 20 100 Td ({text}) Tj ET").as_bytes()),
            stream("/Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8", &[0x80]),
            stream("", b"q 100 0 0 100 20 20 cm /Im Do Q"),
        ];
        if !image_page {
            objs.truncate(5);
        }
        mkpdf(name, &objs)
    }

    fn txt(s: &str) -> FindQuery {
        FindQuery::Text(s.into())
    }

    #[test]
    fn turkish_fold_dotted_and_dotless_i() {
        assert_eq!(found(txt("ismail"), "\u{130}SMA\u{130}L"), ["\u{130}SMA\u{130}L"]);
        assert_eq!(found(txt("\u{130}SMA\u{130}L"), "ismail"), ["ismail"]);
        assert_eq!(found(txt("I\u{15e}IK"), "\u{131}\u{15f}\u{131}k"), ["\u{131}\u{15f}\u{131}k"]);
        assert_eq!(found(txt("\u{131}\u{15f}\u{131}k"), "I\u{15e}IK"), ["I\u{15e}IK"]);
        assert!(found(txt("ISIK"), "\u{131}\u{15f}\u{131}k").is_empty());
        assert!(found(txt("sik"), "\u{15f}ik").is_empty());
    }

    #[test]
    fn fold_keeps_char_to_rect_index() {
        // i + U+0307 tek `i` olur, boşluk dizisi tek boşluk olur: özgün dizinler kaymamalı.
        let text = "i\u{307}x  \u{130}SMA\u{130}L y";
        assert_eq!(found(txt("x ismail"), text), ["x  \u{130}SMA\u{130}L"]);
        assert_eq!(found(txt("ismail y"), text), ["\u{130}SMA\u{130}L y"]);
        // Eşleşme `i` ile bitiyorsa ardındaki birleşik nokta da kutuya girer.
        assert_eq!(found(txt("xi"), "xi\u{307}z"), ["xi\u{307}"]);
        let t: Vec<char> = text.chars().collect();
        let f = fold(&t);
        assert!(f.start.len() == f.text.len() && f.end.len() == f.text.len());
        assert!(f.start.windows(2).all(|w| w[0] <= w[1]) && f.end.iter().all(|&i| i <= t.len()));
    }

    fn tc(first9: [u32; 9]) -> String {
        let (odd, even) = (first9[0] + first9[2] + first9[4] + first9[6] + first9[8], first9[1] + first9[3] + first9[5] + first9[7]);
        let d10 = (odd * 7 + 9 * even) % 10;
        let d11 = (first9.iter().sum::<u32>() + d10) % 10;
        first9.iter().chain(&[d10, d11]).map(|d| d.to_string()).collect()
    }

    #[test]
    fn tckn_checksum_valid_and_invalid() {
        assert_eq!(found(FindQuery::Tckn, &format!("TC: {TC_OK}.")), [TC_OK]);
        assert!(found(FindQuery::Tckn, "TC: 28491057311").is_empty());
        assert!(found(FindQuery::Tckn, "TC: 28491057320").is_empty());
        let zero = tc([0, 1, 2, 3, 4, 5, 6, 7, 8]);
        assert!(found(FindQuery::Tckn, &zero).is_empty(), "0 ile başlayan");
        assert_eq!(found(FindQuery::Tckn, &tc([1, 2, 3, 4, 5, 6, 7, 8, 9])).len(), 1);
        // Daha uzun rakam dizisinin parçası değil.
        assert!(found(FindQuery::Tckn, &format!("1{TC_OK}")).is_empty());
        assert!(found(FindQuery::Tckn, &format!("{TC_OK}1")).is_empty());
        assert!(found(FindQuery::Tckn, &format!("x{TC_OK}")).is_empty());
    }

    #[test]
    fn tckn_with_spaces() {
        assert_eq!(found(FindQuery::Tckn, "No: 284 910 573 10 son"), ["284 910 573 10"]);
        assert_eq!(found(FindQuery::Tckn, "2849105731 0"), ["2849105731 0"]);
        // Boşluk dizileri katlamada tek boşluk olur; boşluksuz bölünmüş sayı eşleşmez.
        assert_eq!(found(FindQuery::Tckn, "284  910 573 10"), ["284  910 573 10"]);
        assert_eq!(found(FindQuery::Tckn, "284 910 573 1 0 x"), ["284 910 573 1 0"]);
    }

    #[test]
    fn iban_mod97_valid_and_invalid() {
        assert_eq!(found(FindQuery::Iban, &format!("IBAN: {IBAN_OK}")), [IBAN_OK]);
        assert!(found(FindQuery::Iban, "IBAN: TR330006100519786457841327").is_empty());
        assert!(found(FindQuery::Iban, "IBAN: TR33000610051978645784132").is_empty(), "eksik hane");
        assert!(found(FindQuery::Iban, &format!("{IBAN_OK}1")).is_empty(), "daha uzun rakam dizisi");
        assert!(found(FindQuery::Iban, &format!("x{IBAN_OK}")).is_empty());
    }

    #[test]
    fn iban_grouped_and_lowercase() {
        let g = "TR33 0006 1005 1978 6457 8413 26";
        assert_eq!(found(FindQuery::Iban, g), [g]);
        assert_eq!(found(FindQuery::Iban, &g.to_lowercase()), [g.to_lowercase()]);
        assert!(found(FindQuery::Iban, "TR33 0006 1005 1978 6457 841 326").is_empty(), "grup sınırı yanlış");
        assert_eq!(found(FindQuery::Iban, "TR33  0006 1005 1978 6457 8413 26").len(), 1, "boşluk dizisi katlanır");
    }

    #[test]
    fn phone_formats() {
        for ok in ["0532 418 72 90", "+90 (312) 555 12 34", "05324187290", "0 (312) 555-12-34", "532.418.72.90", "+905324187290"] {
            assert_eq!(found(FindQuery::Phone, &format!("Tel: {ok} .")), [ok], "{ok}");
        }
        assert!(found(FindQuery::Phone, "Tel: 532 418 72 9").is_empty(), "9 hane");
        assert!(found(FindQuery::Phone, "Tel: 0132 418 72 90").is_empty(), "ilk hane 2-5 değil");
        assert!(found(FindQuery::Phone, "053241872901").is_empty(), "11 hane");
        assert!(found(FindQuery::Phone, "x05324187290").is_empty());
    }

    #[test]
    fn email_formats() {
        assert_eq!(found(FindQuery::Email, "Yaz: mehmet.demir@eposta.org."), ["mehmet.demir@eposta.org"]);
        assert_eq!(found(FindQuery::Email, "(a_b+c@mail.ornek.com.tr)"), ["a_b+c@mail.ornek.com.tr"]);
        assert_eq!(found(FindQuery::Email, "A@B.CO, c@d.io"), ["A@B.CO", "c@d.io"]);
        assert!(found(FindQuery::Email, "a@b").is_empty());
        assert!(found(FindQuery::Email, "a@b.c").is_empty());
        assert!(found(FindQuery::Email, "a@b..com").is_empty());
        assert!(found(FindQuery::Email, "@eposta.org").is_empty());
    }

    #[test]
    fn text_across_line_break_returns_two_rects() {
        let ws = open("redact_personal.pdf");
        let r = ws.find(txt("mehmet DEMIR".replace('I', "i").as_str()), FIND_MAX_HITS).unwrap();
        // Sayfa 0: başlık, ad soyad, satır sonuyla bölünen; sayfa 1: imza satırı.
        assert_eq!(r.hits.iter().map(|h| (h.page, h.rects.len())).collect::<Vec<_>>(), [(0, 1), (0, 1), (0, 2), (1, 1)]);
        assert!(r.hits.iter().all(|h| h.text == "Mehmet Demir"));
        let two = &r.hits[2];
        assert!(two.rects[0].y < two.rects[1].y && two.rects[0].x > two.rects[1].x);
    }

    #[test]
    fn max_hits_truncates() {
        let ws = open("redact_personal.pdf");
        assert_eq!(ws.find(txt("mehmet"), 2).unwrap().hits.len(), 2);
        assert_eq!(ws.find(txt("mehmet"), 0).unwrap().hits.len(), 0);
        assert!(ws.find(txt("mehmet"), FIND_MAX_HITS).unwrap().hits.len() > 2);
        assert!(ws.find(txt("   "), 10).unwrap().hits.is_empty());
    }

    #[test]
    fn patterns_on_personal_fixture() {
        let ws = open("redact_personal.pdf");
        let n = |q| ws.find(q, FIND_MAX_HITS).unwrap().hits.len();
        assert_eq!((n(FindQuery::Tckn), n(FindQuery::Iban), n(FindQuery::Phone), n(FindQuery::Email)), (2, 2, 3, 1));
    }

    #[test]
    fn no_text_pages_reported() {
        let ocr = open("redact_scan_ocr.pdf").find(FindQuery::Tckn, FIND_MAX_HITS).unwrap();
        assert!(ocr.no_text_pages.is_empty(), "görünmez OCR metni metin sayılır");
        assert_eq!(ocr.hits.len(), 1);
        // Küçük görselli sayfa metinsizdir; metinli sayfa değildir.
        let p = two_page("blank", "aa bb", true);
        let r = Workspace::open(p.clone(), None).unwrap().find(txt("aa"), FIND_MAX_HITS).unwrap();
        std::fs::remove_file(p).ok();
        assert_eq!((r.hits.len(), r.no_text_pages, r.failed_pages, r.truncated), (1, vec![1], vec![], false));
    }

    #[test]
    fn extraction_failure_is_reported_not_blank() {
        // MuPDF bozuk akışlı sayfada hata vermez, boş metin döndürür (broken_page.pdf sayfa 2: metinsiz sayılır).
        let ws = open("broken_page.pdf");
        let r = ws.find(txt("deneme"), FIND_MAX_HITS).unwrap();
        assert_eq!((r.no_text_pages, r.hits.len()), (vec![1], 2));
        // Çıkarma gerçekten hata verirse sayfa "metni yok" değil "aranamadı" olur ve arama sürer.
        let r = ws
            .find_with(txt("deneme"), FIND_MAX_HITS, |i| if i == 1 { Err(CoreError::Internal("x".into())) } else { ws.page_text(i) })
            .unwrap();
        assert_eq!(r.failed_pages, [1], "{r:?}");
        assert!(r.no_text_pages.is_empty());
        assert_eq!(r.hits.iter().map(|h| h.page).collect::<Vec<_>>(), [0, 2], "diğer sayfalar aranır");
    }

    #[test]
    fn truncation_is_reported_and_coverage_completes() {
        let ws = open("redact_personal.pdf");
        let n = ws.find(txt("mehmet demir"), FIND_MAX_HITS).unwrap().hits.len();
        assert_eq!(n, 4);
        let exact = ws.find(txt("mehmet demir"), n).unwrap();
        assert!((exact.hits.len(), exact.truncated) == (4, false), "tam sınırda kesilmez");
        let cut = ws.find(txt("mehmet demir"), n - 1).unwrap();
        assert!((cut.hits.len(), cut.truncated) == (3, true));
        let zero = ws.find(txt("mehmet"), 0).unwrap();
        assert!(zero.hits.is_empty() && zero.truncated);
        // Üst sınırdan sonraki metinsiz sayfa yine de bildirilir.
        let p = two_page("cap", "aa aa aa", true);
        let r = Workspace::open(p.clone(), None).unwrap().find(txt("aa"), 1).unwrap();
        std::fs::remove_file(p).ok();
        assert!(r.truncated && r.hits.len() == 1 && r.no_text_pages == [1]);
    }

    #[test]
    fn email_ascii_case_and_token_boundaries() {
        assert_eq!(found(FindQuery::Email, "BILGI@EXAMPLE.COM"), ["BILGI@EXAMPLE.COM"]);
        assert!(found(FindQuery::Email, "\u{e9}lise@example.org").is_empty(), "lise@ parçası dönmez");
        assert!(found(FindQuery::Email, "a@example.org\u{e9}").is_empty());
        assert!(found(FindQuery::Email, "a@b.org-").is_empty(), "tire kırpılmaz");
        assert_eq!(found(FindQuery::Email, "a@b.org."), ["a@b.org"]);
        assert_eq!(found(FindQuery::Email, "(a@b.org)"), ["a@b.org"]);
        // Birleşik işaret bitişik sözcüğün parçasıdır.
        assert!(found(FindQuery::Email, "o\u{308}zge@example.com").is_empty());
        assert!(found(FindQuery::Email, "a@example.com\u{308}").is_empty());
    }

    #[test]
    fn phone_balanced_parentheses() {
        for ok in ["+90 ( 312 ) 555 12 34", "(312) 555 12 34", "0 (312)5551234", "0(312) 555 12 34", "(0532 418 72 90)", "(+90 532 418 72 90)", "(0312) 555 12 34", "(0532) 418 72 90", "+90 (0532) 418 72 90", "( 0532 418 72 90 )", "(312 555 12 34)"] {
            assert_eq!(found(FindQuery::Phone, &format!("T: {ok} .")), [ok], "{ok}");
        }
        for bad in ["(312 555 12 34", "( 312 555 12 34", "(0532 418 72 90", "312) 555 12 34", "+90 (31 2) 555 12 34", "(3125) 55 12 34"] {
            assert!(found(FindQuery::Phone, bad).is_empty(), "\u{bad}");
        }
    }

    #[test]
    fn trailing_combining_dot_only_after_folded_i() {
        assert_eq!(found(txt("x"), "x\u{307}y"), ["x"]);
        assert_eq!(found(txt("i"), "i\u{307}y"), ["i\u{307}"]);
        assert_eq!(found(txt("\u{130}"), "\u{130}\u{307}"), ["\u{130}\u{307}"]);
    }

    #[test]
    fn canonical_equivalents_match() {
        assert_eq!(found(txt("ismail"), "I\u{307}SMAI\u{307}L"), ["I\u{307}SMAI\u{307}L"]);
        assert_eq!(found(txt("\u{15f}ule"), "s\u{327}ule"), ["s\u{327}ule"]);
        assert_eq!(found(txt("s\u{327}ule"), "\u{15e}ULE"), ["\u{15e}ULE"]);
        assert_eq!(found(txt("g\u{306}o\u{308}c\u{327}u\u{308}"), "x \u{11f}\u{f6}\u{e7}\u{fc} y"), ["\u{11f}\u{f6}\u{e7}\u{fc}"]);
        assert_eq!(found(txt("\u{e2}\u{ee}\u{fb}"), "a\u{302}i\u{302}u\u{302}"), ["a\u{302}i\u{302}u\u{302}"]);
        // Aksan yine de katlanmaz.
        assert!(found(txt("sule"), "s\u{327}ule").is_empty());
        // Kutu aralığı birleşik işareti de kapsar.
        assert_eq!(found(txt("ule"), "s\u{327}ule x"), ["ule"]);
    }

    #[test]
    fn free_text_scan_is_linear_and_correct() {
        assert_eq!(found(txt("aab"), "aaab aab"), ["aab", "aab"]);
        assert_eq!(found(txt("aa"), "aaaaa").len(), 2);
        let big: String = "a".repeat(200_000);
        assert!(found(txt(&format!("{}b", "a".repeat(50_000))), &big).is_empty());
    }

    #[test]
    fn ligature_hit_has_usable_rect_and_query_folds() {
        let p = two_page("lig", "a\x01b fin", false);
        let mut ws = Workspace::open(p.clone(), None).unwrap();
        std::fs::remove_file(p).ok();
        // Çıkarma "fi" üretir, `i`nin kutusu sıfır genişlikli: yalnız `i` eşleşmesi yine de kullanılabilir kutu verir.
        let r = ws.find(txt("i"), FIND_MAX_HITS).unwrap();
        assert!(r.hits.len() >= 2);
        for h in &r.hits {
            assert!(h.rects.iter().all(|q| q.w >= 1. && q.h >= 1.), "{h:?} {:?}", h.rects);
        }
        assert!(r.hits[0].rects[0].w >= 6.9, "bağ harfinin kutusu kullanılır: {:?}", r.hits[0].rects[0]);
        // Bağ karakteriyle yazılan sorgu eşleşir.
        assert_eq!(ws.find(txt("a\u{FB01}b"), FIND_MAX_HITS).unwrap().hits.len(), 1);
        // Ve toplu ekleme reddedilmez.
        let items: Vec<_> = r.hits.iter().flat_map(|h| h.rects.iter().map(move |q| (h.page, *q, Fill::White))).collect();
        assert!(ws.apply_draft(DraftOp::Add(items)).is_ok());
    }

    #[test]
    fn off_page_hits_are_hidden_not_returned() {
        // Kırpılmış sayfa: MediaBox 300x200, görünen CropBox 100x100; ikinci "aa" kutunun dışında.
        let objs = vec![
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /CropBox [0 0 100 100] /Contents 4 0 R {FONT} >>").into_bytes(),
            stream("", b"BT /F1 14 Tf 10 50 Td (aa) Tj 190 0 Td (aa) Tj ET"),
        ];
        let p = mkpdf("crop", &objs);
        let mut ws = Workspace::open(p.clone(), None).unwrap();
        std::fs::remove_file(p).ok();
        let r = ws.find(txt("aa"), FIND_MAX_HITS).unwrap();
        assert_eq!((r.hits.len(), r.hidden_hits), (1, 1), "{r:?}");
        let h = &r.hits[0].rects[0];
        assert!(h.x >= 0. && h.y >= 0. && h.x + h.w <= 100.01 && h.y + h.h <= 100.01, "{h:?}");
        // Hepsini işaretle: hiçbir eşleşme toplu eklemeyi bozmaz.
        let items: Vec<_> = r.hits.iter().flat_map(|h| h.rects.iter().map(move |q| (h.page, *q, Fill::White))).collect();
        assert!(ws.apply_draft(DraftOp::Add(items)).is_ok());
        // Gizli eşleşmeler sınırı doldurmaz: 1 görünür eşleşme sınırda kesilmez.
        let r = ws.find(txt("aa"), 1).unwrap();
        assert_eq!((r.hits.len(), r.truncated, r.hidden_hits), (1, false, 1));
    }

    #[test]
    fn hit_split_across_crop_edge_counts_as_hidden() {
        // "ad" üst satırda kutunun dışında, "soyad" altta içinde: tek eşleşme iki satıra bölünür.
        let objs = vec![
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /CropBox [0 0 100 100] /Contents 4 0 R {FONT} >>").into_bytes(),
            stream("", b"BT /F1 14 Tf 10 150 Td (ad) Tj 0 -100 Td (soyad) Tj ET"),
        ];
        let p = mkpdf("cropsplit", &objs);
        let ws = Workspace::open(p.clone(), None).unwrap();
        std::fs::remove_file(p).ok();
        let r = ws.find(txt("ad soyad"), FIND_MAX_HITS).unwrap();
        assert_eq!((r.hits.len(), r.hidden_hits), (1, 1), "{r:?}");
        assert_eq!(r.hits[0].rects.len(), 1, "yalnız görünen satır");
    }

    #[test]
    fn tiny_rects_grow_to_one_point() {
        let q = |x: f32| QuadPt { ul: crate::PointPt { x, y: 5. }, ur: crate::PointPt { x, y: 5. }, ll: crate::PointPt { x, y: 5. }, lr: crate::PointPt { x, y: 5. } };
        let r = bbox(&[&q(10.)]);
        assert!(r.w >= 1. && r.h >= 1. && (r.x + r.w / 2. - 10.).abs() < 1e-4);
    }

    #[test]
    fn duplicate_entry_follows_its_own_rotation() {
        let mut ws = open("redact_personal.pdf");
        let p = |rotation| crate::PageRef { source: 0, page: 0, rotation };
        ws.apply(vec![p(0), p(90)]).unwrap();
        let r = ws.find(FindQuery::Tckn, FIND_MAX_HITS).unwrap();
        let rect = |page| r.hits.iter().find(|h| h.page == page).unwrap().rects[0];
        let (a, b) = (rect(0), rect(1));
        assert!(a.w > a.h * 3., "yatay: {a:?}");
        assert!(b.h > b.w * 3., "90 derece dönmüş girdi: {b:?}");
    }

    #[test]
    fn rects_follow_rotation() {
        let mut ws = open("redact_rotated.pdf");
        let r = ws.find(FindQuery::Tckn, FIND_MAX_HITS).unwrap();
        assert_eq!(r.hits.iter().map(|h| h.page).collect::<Vec<_>>(), [0, 1]);
        for h in &r.hits {
            assert_eq!(h.rects.len(), 1);
            assert!(h.rects[0].h > h.rects[0].w * 3., "dönmüş sayfada metin dikey: {:?}", h.rects[0]);
        }
        // Taslak olarak eklenen kutu ekran uzayında kalır ve eşleşen harflerin hepsini kapsar.
        let items: Vec<_> = r.hits.iter().map(|h| (h.page, h.rects[0], Fill::White)).collect();
        let drafts = ws.apply_draft(DraftOp::Add(items)).unwrap().drafts;
        assert_eq!(drafts.len(), 2);
        for (h, d) in r.hits.iter().zip(&drafts) {
            let (a, b) = (h.rects[0], d.rect);
            assert!([(a.x, b.x), (a.y, b.y), (a.w, b.w), (a.h, b.h)].iter().all(|(p, q)| (p - q).abs() < 0.01), "{a:?} {b:?}");
            let digits: Vec<_> = ws.page_text(h.page).unwrap().into_iter().flat_map(|l| l.chars).filter(|c| TC_OK.contains(c.c)).collect();
            assert!(digits.len() >= 11);
            let covered = digits.iter().filter(|c| {
                [c.quad.ul, c.quad.ur, c.quad.ll, c.quad.lr].iter().all(|p| p.x >= b.x - 0.01 && p.x <= b.x + b.w + 0.01 && p.y >= b.y - 0.01 && p.y <= b.y + b.h + 0.01)
            }).count();
            assert!(covered >= 11, "{covered}");
        }
    }

    #[test]
    fn hit_rects_as_drafts_cover_matched_chars() {
        let mut ws = open("redact_personal.pdf");
        let r = ws.find(FindQuery::Iban, FIND_MAX_HITS).unwrap();
        let items: Vec<_> = r.hits.iter().flat_map(|h| h.rects.iter().map(move |q| (h.page, *q, Fill::Black))).collect();
        let drafts = ws.apply_draft(DraftOp::Add(items)).unwrap().drafts;
        assert_eq!(drafts.len(), 2);
        let chars: Vec<_> = ws.page_text(0).unwrap().into_iter().flat_map(|l| l.chars).collect();
        for d in &drafts {
            let inside = chars.iter().filter(|c| c.c != ' ' && c.quad.ul.x >= d.rect.x - 0.01 && c.quad.lr.x <= d.rect.x + d.rect.w + 0.01 && c.quad.ul.y >= d.rect.y - 0.01 && c.quad.lr.y <= d.rect.y + d.rect.h + 0.01).count();
            assert!(inside >= 26, "{inside}");
        }
    }

    #[test]
    #[ignore]
    fn find_100_pages_under_1s() {
        let ws = open("redact_100.pdf");
        for (name, q) in [("text", txt("mehmet demir")), ("tckn", FindQuery::Tckn), ("iban", FindQuery::Iban), ("phone", FindQuery::Phone), ("email", FindQuery::Email)] {
            let t = std::time::Instant::now();
            let r = ws.find(q, usize::MAX).unwrap();
            let ms = t.elapsed().as_secs_f64() * 1000.;
            eprintln!("find {name}: {} hits, {ms:.1} ms", r.hits.len());
            assert!(r.hits.len() >= 100 && ms < 1000., "{name}");
        }
    }
}
