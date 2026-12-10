//! Ara modelden Markdown (saf kurallar, MuPDF yok).
use super::model::{Block, Line, PageModel, Span};
use std::collections::{BTreeSet, HashMap, HashSet};

pub(crate) struct MdOptions {
    pub strip_headers: bool,
    /// `.md` içindeki göreli resim klasörü adı.
    pub images_dir: String,
}

/// Başlık eşiği: gövde boyutunun 1,15 katı.
const HEADING_RATIO: f32 = 1.15;
const MAX_HEADING_CHARS: usize = 120;
/// İkinci düzey liste için gereken ek girinti (pt).
const NESTED_INDENT: f32 = 12.;
const ZONE: f32 = 0.08;
const BULLETS: &str = "•◦▪‣·";
const TR_ALPHABET: &str = "abcçdefgğhıijklmnoöprsştuüvyz";

enum Elem {
    Heading { size: i32, text: String },
    Para(Vec<Span>),
    Item { level: usize, marker: String, spans: Vec<Span>, x0: f32 },
    /// Hazır Markdown blokları (tablo, resim, yatay çizgi).
    Raw(Vec<String>),
    /// Çitli kod bloğunun satırları (çitler hariç).
    Code(Vec<String>),
    /// Alıntı: içindeki öğeler `> ` önekiyle yazılır.
    Quote(Vec<Elem>),
}

enum Cur {
    None,
    Heading(i32),
    Para,
    Item(f32),
}

/// Belgenin bu kadarından fazlası sabit aralıklıysa (daktilo belgesi) kod algılanmaz.
const MAX_MONO_SHARE: f32 = 0.6;

pub(crate) fn to_markdown(pages: &[PageModel], opts: &MdOptions) -> String {
    let drops = if opts.strip_headers && pages.len() >= 2 { header_footer_drops(pages) } else { vec![HashSet::new(); pages.len()] };
    let body = body_size(pages, &drops);
    let code_ok = mono_share(pages, &drops) <= MAX_MONO_SHARE;
    // Daktilo belgesinde sabit aralık yazı tipi kod anlamına gelmez: işaretler silinir.
    let plain_pages: Vec<PageModel>;
    let pages = if code_ok {
        pages
    } else {
        plain_pages = pages.iter().cloned().map(|mut p| {
            for block in &mut p.blocks {
                if let Block::Text { lines, .. } = block {
                    lines.iter_mut().flat_map(|l| l.spans.iter_mut()).for_each(|s| s.mono = false);
                }
            }
            p
        }).collect();
        &plain_pages
    };
    let mut elems: Vec<Elem> = Vec::new();
    let mut prev_had_content = false;
    for (pi, page) in pages.iter().enumerate() {
        let start = elems.len();
        build_page(page, &drops[pi], body, code_ok, &opts.images_dir, &mut elems);
        let has_content = elems.len() > start;
        // Boş sayfa paragraf sürekliliğini keser.
        if prev_had_content {
            join_across_pages(&mut elems, start);
        }
        prev_had_content = has_content;
    }
    let mut sizes = BTreeSet::new();
    collect_heading_sizes(&elems, &mut sizes);
    let level_of = |size: i32| sizes.iter().rev().position(|s| *s == size).map_or(3, |p| (p + 1).min(3));
    let blocks = render_elems(&elems, &level_of);
    if blocks.is_empty() {
        return String::new();
    }
    blocks.join("\r\n\r\n") + "\r\n"
}

fn collect_heading_sizes(elems: &[Elem], sizes: &mut BTreeSet<i32>) {
    for elem in elems {
        match elem {
            Elem::Heading { size, .. } => {
                sizes.insert(*size);
            }
            Elem::Quote(inner) => collect_heading_sizes(inner, sizes),
            _ => {}
        }
    }
}

/// Öğeleri Markdown bloklarına çevirir (ardışık liste maddeleri tek blok).
fn render_elems(elems: &[Elem], level_of: &dyn Fn(i32) -> usize) -> Vec<String> {
    let mut blocks: Vec<String> = Vec::new();
    let mut list: Vec<String> = Vec::new();
    for elem in elems {
        if let Elem::Item { level, marker, spans, .. } = elem {
            let text = render_spans(spans, true);
            list.push(format!("{}{marker} {text}", "    ".repeat(level - 1)));
            continue;
        }
        if !list.is_empty() {
            blocks.push(list.join("\r\n"));
            list.clear();
        }
        match elem {
            Elem::Heading { size, text } => blocks.push(format!("{} {}", "#".repeat(level_of(*size)), escape_closing_hashes(text))),
            Elem::Para(spans) => {
                let text = render_spans(spans, true);
                if !text.is_empty() {
                    blocks.push(text);
                }
            }
            Elem::Raw(raw) => blocks.extend(raw.iter().cloned()),
            Elem::Code(lines) => blocks.push(code_fence(lines)),
            Elem::Quote(inner) => {
                let text = render_elems(inner, level_of).join("\r\n\r\n");
                if !text.is_empty() {
                    blocks.push(text.split("\r\n").map(|l| if l.is_empty() { ">".to_owned() } else { format!("> {l}") }).collect::<Vec<_>>().join("\r\n"));
                }
            }
            Elem::Item { .. } => unreachable!(),
        }
    }
    if !list.is_empty() {
        blocks.push(list.join("\r\n"));
    }
    blocks
}

/// Çit, kodun içindeki en uzun ters tırnak dizisinden uzun olur (en az 3).
fn code_fence(lines: &[String]) -> String {
    let longest = lines.iter().flat_map(|l| l.split(|c| c != '`')).map(str::len).max().unwrap_or(0);
    let fence = "`".repeat((longest + 1).max(3));
    format!("{fence}\r\n{}\r\n{fence}", lines.join("\r\n"))
}

/// Yazılacak (ayıklanmamış) resim dosya adları, ilk görünme sırasıyla; ayıklanan üst/alt bilgi resmi dahil değildir.
pub(crate) fn kept_images(pages: &[PageModel], strip_headers: bool) -> Vec<String> {
    let drops = if strip_headers && pages.len() >= 2 { header_footer_drops(pages) } else { vec![HashSet::new(); pages.len()] };
    let mut names: Vec<String> = Vec::new();
    for (pi, page) in pages.iter().enumerate() {
        for (bi, block) in page.blocks.iter().enumerate() {
            if let Block::Image { name, .. } = block {
                if !drops[pi].contains(&(bi, usize::MAX)) && !names.contains(name) {
                    names.push(name.clone());
                }
            }
        }
    }
    names
}

fn mono_share(pages: &[PageModel], drops: &[HashSet<(usize, usize)>]) -> f32 {
    let (mut mono, mut all) = (0usize, 0usize);
    for (pi, page) in pages.iter().enumerate() {
        for (bi, block) in page.blocks.iter().enumerate() {
            let Block::Text { lines, .. } = block else { continue };
            for line in lines.iter().enumerate().filter(|(li, _)| !drops[pi].contains(&(bi, *li))).map(|(_, l)| l) {
                for span in &line.spans {
                    let n = span.text.chars().filter(|c| !c.is_whitespace()).count();
                    all += n;
                    if span.mono {
                        mono += n;
                    }
                }
            }
        }
    }
    if all == 0 { 0. } else { mono as f32 / all as f32 }
}

// ---- üst/alt bilgi ----

fn line_text(line: &Line) -> String {
    line.spans.iter().map(|s| s.text.as_str()).collect()
}

/// Sayfa yüksekliğinin üst (`Some(true)`) ya da alt (`Some(false)`) %8'inde mi.
fn zone(line: &Line, height: f32) -> Option<bool> {
    zone_y((line.bbox[1] + line.bbox[3]) / 2., height)
}

fn zone_y(cy: f32, height: f32) -> Option<bool> {
    if cy <= height * ZONE {
        Some(true)
    } else if cy >= height * (1. - ZONE) {
        Some(false)
    } else {
        None
    }
}

#[derive(PartialEq)]
enum PageNo {
    /// "Sayfa 3 / 12", "page 3", "3 / 12", "- 3 -": kesin sayfa numarası.
    Marked,
    /// Yalnız sayı; ancak artan bir dizi oluşturuyorsa sayfa numarasıdır.
    Lone(u64),
}

fn all_digits(s: &str) -> bool {
    !s.is_empty() && s.len() <= 9 && s.chars().all(|c| c.is_ascii_digit())
}

fn page_number(text: &str) -> Option<PageNo> {
    let t = text.trim().to_lowercase();
    let dash = |c: char| matches!(c, '-' | '–' | '—');
    if let Some(inner) = t.strip_prefix(dash).and_then(|r| r.strip_suffix(dash)) {
        return all_digits(inner.trim()).then_some(PageNo::Marked);
    }
    let mut rest = t.as_str();
    let mut word = false;
    if let Some(r) = rest.strip_prefix("sayfa").or_else(|| rest.strip_prefix("page")) {
        rest = r.trim_start_matches(['.', ':', ' ', '\u{a0}']);
        word = true;
    }
    let digits_end = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
    let (digits, after) = rest.split_at(digits_end);
    if !all_digits(digits) {
        return None;
    }
    let after = after.trim();
    let total = !after.is_empty();
    if total {
        let n = after.strip_prefix('/').or_else(|| after.strip_prefix("of"))?;
        if !all_digits(n.trim()) {
            return None;
        }
    }
    Some(if word || total { PageNo::Marked } else { PageNo::Lone(digits.parse().ok()?) })
}

/// Rakamlar `#` olur, boşluklar tek boşluğa iner.
fn normalise(text: &str) -> String {
    let mapped: String = text.chars().map(|c| if c.is_ascii_digit() { '#' } else { c }).collect();
    mapped.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Aynı satırın tekrarı sayılması için dikey konum farkı sınırı (pt).
const SAME_POSITION: f32 = 6.;

#[derive(Clone, Copy)]
struct Spot {
    page: usize,
    block: usize,
    line: usize,
    /// Satır ortasının dikey konumu.
    y: f32,
    /// Görüntülenen kutu; resim ve çizgilerde de eşleşmeli (`strict`), metinde yalnız `y` yeter.
    rect: [f32; 4],
    strict: bool,
}

fn rect_close(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() <= SAME_POSITION)
}

fn header_footer_drops(pages: &[PageModel]) -> Vec<HashSet<(usize, usize)>> {
    let mut drops = vec![HashSet::new(); pages.len()];
    // Anahtar bantı (üst/alt) içerir: üstteki "Fatura 12" ile alttaki "Fatura 34" aynı sayılmaz.
    let mut keys: HashMap<(bool, String), Vec<Spot>> = HashMap::new();
    let mut lones: [Vec<(u64, Spot)>; 2] = [Vec::new(), Vec::new()];
    for (pi, page) in pages.iter().enumerate() {
        for (bi, block) in page.blocks.iter().enumerate() {
            // Üst/alt bantta her sayfada tekrar eden resim ve çizgi de üst bilgi gibi ayıklanır (aynı dosya adı = aynı resim).
            let keyed = match block {
                Block::Image { name, bbox } => Some((format!("\u{1}img:{name}"), *bbox)),
                Block::Rule { bbox } => Some(("\u{1}rule".to_owned(), *bbox)),
                _ => None,
            };
            if let Some((key, bbox)) = keyed {
                let cy = (bbox[1] + bbox[3]) / 2.;
                if let Some(top) = zone_y(cy, page.height) {
                    keys.entry((top, key)).or_default().push(Spot { page: pi, block: bi, line: usize::MAX, y: cy, rect: bbox, strict: true });
                }
                continue;
            }
            // Tablolar hiçbir zaman ayıklanmaz.
            let Block::Text { lines, .. } = block else { continue };
            for (li, line) in lines.iter().enumerate() {
                let text = line_text(line);
                let Some(top) = zone(line, page.height).filter(|_| !text.trim().is_empty()) else { continue };
                let spot = Spot { page: pi, block: bi, line: li, y: (line.bbox[1] + line.bbox[3]) / 2., rect: line.bbox, strict: false };
                match page_number(&text) {
                    Some(PageNo::Marked) => {
                        drops[pi].insert((bi, li));
                    }
                    Some(PageNo::Lone(n)) => lones[usize::from(top)].push((n, spot)),
                    None => keys.entry((top, normalise(&text))).or_default().push(spot),
                }
            }
        }
    }
    for spots in keys.values_mut() {
        spots.sort_by(|a, b| a.y.total_cmp(&b.y));
        // Yakın konumdaki (resim/çizgide kutusu da yakın) kayıtlar bir küme; küme en az 2 farklı sayfaya yayılıyorsa tekrardır (aynı sayfadaki çift sayılmaz).
        let mut clusters: Vec<Vec<Spot>> = Vec::new();
        for spot in spots.iter() {
            match clusters.iter_mut().find(|c| (spot.y - c[0].y).abs() <= SAME_POSITION && (!spot.strict || rect_close(c[0].rect, spot.rect))) {
                Some(cluster) => cluster.push(*spot),
                None => clusters.push(vec![*spot]),
            }
        }
        for cluster in &clusters {
            drop_cluster(cluster, &mut drops);
        }
    }
    for band in &lones {
        // Sayfa numarası: sabit konum, sayfalar artarken değer sayfa farkı kadar artar (M8).
        let mut sorted: Vec<&(u64, Spot)> = band.iter().collect();
        sorted.sort_by_key(|(_, s)| s.page);
        let steady = sorted.windows(2).all(|w| {
            let (a, b) = (w[0], w[1]);
            b.1.page > a.1.page && (b.1.y - a.1.y).abs() <= SAME_POSITION && b.0 > a.0 && b.0 - a.0 == (b.1.page - a.1.page) as u64
        });
        if sorted.len() >= 2 && steady {
            for (_, s) in sorted {
                drops[s.page].insert((s.block, s.line));
            }
        }
    }
    drops
}

fn drop_cluster(cluster: &[Spot], drops: &mut [HashSet<(usize, usize)>]) {
    let pages: HashSet<usize> = cluster.iter().map(|s| s.page).collect();
    if pages.len() >= 2 {
        for s in cluster {
            drops[s.page].insert((s.block, s.line));
        }
    }
}

// ---- boyutlar ----

fn size_key(size: f32) -> i32 {
    (size * 2.).round() as i32
}

fn is_blank(span: &Span) -> bool {
    span.text.trim().is_empty()
}

/// Satırın baskın (karakter sayısına göre) boyutu.
fn line_size(line: &Line) -> i32 {
    let mut counts: HashMap<i32, usize> = HashMap::new();
    for span in &line.spans {
        *counts.entry(size_key(span.size)).or_default() += span.text.chars().filter(|c| !c.is_whitespace()).count();
    }
    counts.into_iter().max_by_key(|&(key, n)| (n, -key)).map_or(0, |(key, _)| key)
}

fn body_size(pages: &[PageModel], drops: &[HashSet<(usize, usize)>]) -> i32 {
    let mut counts: HashMap<i32, usize> = HashMap::new();
    for (pi, page) in pages.iter().enumerate() {
        for (bi, block) in page.blocks.iter().enumerate() {
            let Block::Text { lines, .. } = block else { continue };
            for (li, line) in lines.iter().enumerate() {
                if drops[pi].contains(&(bi, li)) {
                    continue;
                }
                for span in &line.spans {
                    *counts.entry(size_key(span.size)).or_default() += span.text.chars().filter(|c| !c.is_whitespace()).count();
                }
            }
        }
    }
    // Eşitlikte küçük boyut gövde sayılır.
    counts.into_iter().max_by_key(|&(key, n)| (n, -key)).map_or(0, |(key, _)| key)
}

// ---- sayfa → öğeler ----

/// Yol bileşenini yüzde kodlar (boşluk, `#`, `%`, parantez …); ASCII dışı karakterler olduğu gibi kalır.
fn encode_component(part: &str) -> String {
    let mut out = String::with_capacity(part.len());
    for ch in part.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '.' | '_' | '~') || !ch.is_ascii() {
            out.push(ch);
        } else {
            out.push_str(&format!("%{:02X}", ch as u32));
        }
    }
    out
}

fn build_page(page: &PageModel, dropped: &HashSet<(usize, usize)>, body: i32, code_ok: bool, images_dir: &str, elems: &mut Vec<Elem>) {
    for (bi, block) in page.blocks.iter().enumerate() {
        match block {
            Block::Image { .. } | Block::Rule { .. } if dropped.contains(&(bi, usize::MAX)) => {}
            Block::Image { name, .. } => {
                let path = if images_dir.is_empty() { encode_component(name) } else { format!("{}/{}", encode_component(images_dir), encode_component(name)) };
                let link = format!("![]({path})");
                elems.push(Elem::Raw(vec![link]));
            }
            Block::Rule { .. } => elems.push(Elem::Raw(vec!["---".to_owned()])),
            Block::Table { rows, .. } => {
                let raw = table_blocks(rows);
                if !raw.is_empty() {
                    elems.push(Elem::Raw(raw));
                }
            }
            Block::Text { lines, quote, .. } => {
                let kept: Vec<&Line> = lines.iter().enumerate().filter(|(li, _)| !dropped.contains(&(bi, *li))).map(|(_, l)| l).collect();
                if *quote {
                    let mut inner = Vec::new();
                    build_text_block(&kept, body, code_ok, &mut inner);
                    if inner.is_empty() {
                    } else if let Some(Elem::Quote(prev)) = elems.last_mut() {
                        // Ardışık alıntı blokları tek alıntıdır (aralarında boş `>` satırı).
                        prev.extend(inner);
                    } else {
                        elems.push(Elem::Quote(inner));
                    }
                } else {
                    build_text_block(&kept, body, code_ok, elems);
                }
            }
        }
    }
}

/// Sabit aralıklı (kod) satır: boş olmayan bütün parçalar `mono`.
fn is_code_line(line: &Line) -> bool {
    line.spans.iter().any(|s| !is_blank(s)) && line.spans.iter().filter(|s| !is_blank(s)).all(|s| s.mono)
}

/// Ardışık kod satırlarını çitli bloğun satırlarına çevirir: çıkarılan boşluklar (baştaki girinti dahil ortak girinti, sondaki ve içteki boşluklar) olduğu gibi kalır.
/// Yalnız metinde olmayıp konumdan gelen girinti (sola göre kayma) eklenir; boş satır yalnız geometriden gelir:
/// iki satır arası, bloktaki en küçük satır aralığının (en çok 1,3 satır yüksekliği) 1,5 katına varırsa.
fn code_lines(run: &[&Line]) -> Vec<String> {
    let width = |l: &Line| (l.bbox[2] - l.bbox[0]) / line_text(l).chars().count().max(1) as f32;
    let mut widths: Vec<f32> = run.iter().map(|l| width(l)).collect();
    widths.sort_by(f32::total_cmp);
    let cw = widths[widths.len() / 2].max(1.);
    let min_x = run.iter().map(|l| l.bbox[0]).fold(f32::MAX, f32::min);
    let mut heights: Vec<f32> = run.iter().map(|l| l.bbox[3] - l.bbox[1]).collect();
    heights.sort_by(f32::total_cmp);
    let min_pitch = run.windows(2).map(|w| w[1].bbox[1] - w[0].bbox[1]).filter(|p| *p > 0.).fold(f32::MAX, f32::min);
    let reference = min_pitch.min(1.3 * heights[heights.len() / 2]).max(1.);
    let mut out: Vec<String> = Vec::new();
    for (i, l) in run.iter().enumerate() {
        if i > 0 {
            let gap = l.bbox[1] - run[i - 1].bbox[1];
            if gap >= 1.5 * reference {
                let blanks = (gap / reference).round() as i32 - 1;
                out.extend((0..blanks.clamp(0, 2)).map(|_| String::new()));
            }
        }
        let shift = ((l.bbox[0] - min_x) / cw).round().max(0.) as usize;
        out.push(format!("{}{}", " ".repeat(shift), line_text(l)));
    }
    out
}

fn build_text_block(lines: &[&Line], body: i32, code_ok: bool, elems: &mut Vec<Elem>) {
    let mut cur = Cur::None;
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        index += 1;
        if line.spans.iter().all(is_blank) {
            continue;
        }
        // En az iki ardışık sabit aralıklı satır çitli kod bloğudur; tek satır satır içi kod olarak kalır.
        if code_ok && is_code_line(line) {
            let mut run = vec![line];
            while index < lines.len() && is_code_line(lines[index]) {
                run.push(lines[index]);
                index += 1;
            }
            if run.len() >= 2 {
                elems.push(Elem::Code(code_lines(&run)));
                cur = Cur::None;
                continue;
            }
            index -= run.len() - 1;
        }
        let text = line_text(line);
        let size = line_size(line);
        let by_size = size as f32 >= body as f32 * HEADING_RATIO;
        let by_bold = lines.len() == 1
            && line.spans.iter().filter(|s| !is_blank(s)).all(|s| s.bold)
            && text.trim().chars().count() <= MAX_HEADING_CHARS
            && !text.trim().ends_with('.');
        if by_size || by_bold {
            let plain = render_spans(&line.spans, false);
            if let (Cur::Heading(prev), Some(Elem::Heading { text: last, .. })) = (&cur, elems.last_mut()) {
                if *prev == size {
                    last.push(' ');
                    last.push_str(&plain);
                    continue;
                }
            }
            elems.push(Elem::Heading { size, text: plain });
            cur = Cur::Heading(size);
            continue;
        }
        let x0 = line.bbox[0];
        // Liste işareti; işaretsiz onay kutusu satırı da madde olur.
        let marked = list_marker(&text).map(|(marker, strip)| (marker, strip_chars(&line.spans, strip)));
        let item = match marked {
            Some(found) => Some(found),
            None => checkbox_prefix(&text).map(|_| ("-".to_owned(), line.spans.clone())),
        };
        if let Some((mut marker, mut spans)) = item {
            if let Some((checked, strip)) = checkbox_prefix(&spans.iter().map(|s| s.text.as_str()).collect::<String>()) {
                spans = strip_chars(&spans, strip);
                marker = format!("{marker} [{}]", if checked { 'x' } else { ' ' });
            }
            let base = elems.iter().rev().take_while(|e| matches!(e, Elem::Item { .. })).filter_map(|e| if let Elem::Item { x0, .. } = e { Some(*x0) } else { None }).fold(x0, f32::min);
            let level = if x0 - base >= NESTED_INDENT { 2 } else { 1 };
            elems.push(Elem::Item { level, marker, spans, x0 });
            cur = Cur::Item(x0);
            continue;
        }
        match (&cur, elems.last_mut()) {
            (Cur::Item(item_x0), Some(Elem::Item { spans, .. })) if x0 > item_x0 + 1. => join_spans(spans, line.spans.clone(), !line.block_break),
            (Cur::Para, Some(Elem::Para(spans))) => join_spans(spans, line.spans.clone(), !line.block_break),
            _ => {
                elems.push(Elem::Para(line.spans.clone()));
                cur = Cur::Para;
            }
        }
    }
}

/// Onay kutusu: `☑ ☒ ✓ ✔` işaretli, `☐` boş, ya da `[x]` / `[ ]` yazısı. (işaretli mi, baştan atılacak karakter sayısı).
fn checkbox_prefix(text: &str) -> Option<(bool, usize)> {
    let lead = text.chars().take_while(|c| c.is_whitespace()).count();
    let chars: Vec<char> = text.chars().skip(lead).collect();
    let (checked, len) = match chars.first()? {
        '☑' | '☒' | '✓' | '✔' | '✅' => (true, 1),
        '☐' | '⬜' => (false, 1),
        '[' if chars.get(2) == Some(&']') && matches!(chars.get(1), Some('x' | 'X' | ' ')) => (chars[1] != ' ', 3),
        _ => return None,
    };
    if chars.get(len).is_some_and(|c| !c.is_whitespace()) {
        return None;
    }
    Some((checked, lead + len + chars.iter().skip(len).take_while(|c| c.is_whitespace()).count()))
}

/// Liste işareti: (Markdown işareti, baştan atılacak karakter sayısı).
fn list_marker(text: &str) -> Option<(String, usize)> {
    let lead = text.chars().take_while(|c| c.is_whitespace()).count();
    let chars: Vec<char> = text.chars().skip(lead).collect();
    let first = *chars.first()?;
    let spaces = |from: usize| chars.iter().skip(from).take_while(|c| c.is_whitespace()).count();
    let is_space = |i: usize| chars.get(i).is_some_and(|c| c.is_whitespace());
    // İşaret satırın sonunda da olabilir (numara ve metin ayrı satırlar).
    let ends_or_space = |i: usize| i >= chars.len() || chars[i].is_whitespace();
    if BULLETS.contains(first) || (matches!(first, '–' | '-' | '*') && is_space(1)) {
        return Some(("-".into(), lead + 1 + spaces(1)));
    }
    let digits = chars.iter().take_while(|c| c.is_ascii_digit()).count();
    if (1..=3).contains(&digits) && matches!(chars.get(digits), Some('.' | ')')) && ends_or_space(digits + 1) {
        let number: String = chars[..digits].iter().collect();
        return Some((format!("{}.", number.parse::<u32>().ok()?), lead + digits + 1 + spaces(digits + 1)));
    }
    if TR_ALPHABET.contains(first) && matches!(chars.get(1), Some('.' | ')')) && ends_or_space(2) {
        let index = TR_ALPHABET.chars().position(|c| c == first)? + 1;
        return Some((format!("{index}."), lead + 2 + spaces(2)));
    }
    None
}

/// Satır başından `n` karakteri atar (liste işareti).
fn strip_chars(spans: &[Span], mut n: usize) -> Vec<Span> {
    let mut out = Vec::new();
    for span in spans {
        let count = span.text.chars().count();
        if n >= count {
            n -= count;
            continue;
        }
        let text: String = span.text.chars().skip(n).collect();
        n = 0;
        out.push(Span { text, ..span.clone() });
    }
    out
}

fn same_style(a: &Span, b: &Span) -> bool {
    a.bold == b.bold && a.italic == b.italic && a.link == b.link && a.mono == b.mono && a.strike == b.strike && (a.size - b.size).abs() < 0.5
}

/// Sonraki satırı paragrafa katar; satır sonu tiresi ve ardından küçük harf gelirse tire atılır.
fn join_spans(dst: &mut Vec<Span>, mut src: Vec<Span>, dehyphenate: bool) {
    if let Some(first) = src.first_mut() {
        first.text = first.text.trim_start().to_owned();
    }
    if let Some(last) = dst.last_mut() {
        let trimmed = last.text.trim_end().to_owned();
        last.text = trimmed;
        let mut tail = last.text.chars().rev();
        let before_hyphen = tail.next().filter(|c| matches!(c, '-' | '\u{ad}')).and_then(|_| tail.next());
        let next_lower = src.iter().flat_map(|s| s.text.chars()).find(|c| !c.is_whitespace()).is_some_and(char::is_lowercase);
        // Orijinal blok sınırında (`dehyphenate` kapalı) ya da küçük harfle devam etmeyen satırda tire kalır.
        if dehyphenate && before_hyphen.is_some_and(char::is_alphabetic) && next_lower {
            last.text.pop();
        } else {
            last.text.push(' ');
        }
    }
    dst.extend(src);
    // Aynı biçimli komşu parçaları birleştir (işaretler tek parça sarsın).
    let mut merged: Vec<Span> = Vec::with_capacity(dst.len());
    for span in dst.drain(..) {
        match merged.last_mut() {
            Some(last) if same_style(last, &span) => last.text.push_str(&span.text),
            _ if span.text.is_empty() => {}
            _ => merged.push(span),
        }
    }
    *dst = merged;
}

fn ends_sentence(spans: &[Span]) -> bool {
    spans.iter().rev().flat_map(|s| s.text.chars().rev()).find(|c| !c.is_whitespace()).is_some_and(|c| matches!(c, '.' | ':' | '?' | '!'))
}

/// Sayfa sonunda yarım kalan paragraf sonraki sayfanın ilk paragrafıyla birleşir.
fn join_across_pages(elems: &mut Vec<Elem>, start: usize) {
    if start == 0 || start >= elems.len() || !matches!(elems[start], Elem::Para(_)) {
        return;
    }
    let (head, tail) = elems.split_at_mut(start);
    if let (Some(Elem::Para(prev)), Elem::Para(next)) = (head.last_mut(), &tail[0]) {
        if !ends_sentence(prev) {
            join_spans(prev, next.clone(), true);
            elems.remove(start);
        }
    }
}

// ---- tablo ----

fn table_blocks(rows: &[Vec<String>]) -> Vec<String> {
    let cell = |c: &str| escape_inline(&c.split_whitespace().collect::<Vec<_>>().join(" "));
    let rows: Vec<Vec<String>> = rows.iter().map(|r| r.iter().map(|c| cell(c)).collect()).collect();
    if rows.iter().all(|r| r.iter().all(String::is_empty)) {
        return Vec::new();
    }
    let width = rows[0].len();
    if width == 0 || rows.iter().any(|r| r.len() != width) {
        // Güvenilmeyen tablo: yazı kaybolmasın, satırlar düz paragraf olur.
        return rows.iter().map(|r| r.iter().filter(|c| !c.is_empty()).cloned().collect::<Vec<_>>().join(" ")).filter(|l| !l.is_empty()).map(|l| escape_line_start(&l)).collect();
    }
    let row = |r: &Vec<String>| format!("| {} |", r.iter().map(|c| c.replace('|', "\\|")).collect::<Vec<_>>().join(" | "));
    let mut out = vec![row(&rows[0]), format!("| {} |", vec!["---"; width].join(" | "))];
    out.extend(rows[1..].iter().map(row));
    vec![out.join("\r\n")]
}

// ---- yazım ----

/// Metni Markdown'da kelimesi kelimesine görünecek biçimde kaçırır (satır içi): `\ * _ [ ] ` `, `&` + varlık, `<` + etiket/yorum, `~~`.
fn escape_inline(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    for (i, &c) in chars.iter().enumerate() {
        let next = chars.get(i + 1).copied();
        let special = match c {
            '*' | '_' | '[' | ']' | '\\' | '`' => true,
            '&' => next.is_some_and(|n| n.is_ascii_alphanumeric() || n == '#'),
            '<' => next.is_some_and(|n| n.is_ascii_alphabetic() || matches!(n, '!' | '/' | '?')),
            '~' => true,
            _ => false,
        };
        if special {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Başlık sonundaki `#` dizisi (öncesinde boşluk varsa ya da metnin tamamıysa) ATX kapanışı sayılıp yutulur; ilk `#` kaçırılır.
fn escape_closing_hashes(text: &str) -> String {
    let core = text.trim_end_matches('#');
    if core.len() == text.len() || !(core.is_empty() || core.ends_with(' ')) {
        return text.to_owned();
    }
    format!("{core}\\{}", &text[core.len()..])
}

/// Satır başında Markdown söz dizimi olacak karakterleri kaçırır (`#`, `>`, `+`, `-`, `=`, `` ` ``, `~`, `1.`); `---` ve `===` çizgi olmaz.
fn escape_line_start(text: &str) -> String {
    let Some(first) = text.chars().next() else { return String::new() };
    if matches!(first, '#' | '>' | '+' | '-' | '=' | '`' | '~') {
        return format!("\\{text}");
    }
    let digits = text.chars().take_while(char::is_ascii_digit).count();
    if (1..=9).contains(&digits) {
        let mut rest = text[digits..].chars();
        if let (Some(p @ ('.' | ')')), next) = (rest.next(), rest.next()) {
            if next.is_none_or(char::is_whitespace) {
                return format!("{}\\{p}{}",&text[..digits], &text[digits + 1..]);
            }
        }
    }
    text.to_owned()
}

fn link_target(url: &str) -> String {
    url.chars()
        .map(|c| match c {
            ' ' => "%20".to_owned(),
            '(' => "%28".to_owned(),
            ')' => "%29".to_owned(),
            '<' => "%3C".to_owned(),
            '>' => "%3E".to_owned(),
            c => c.to_string(),
        })
        .collect()
}

/// Parçaları Markdown'a çevirir; `marks` kapalıysa kalın/italik/bağlantı yazılmaz (başlık).
/// Kalın/italik işaretleri sözcük sınırında durur: baş ve sondaki boşluk işaretin dışında kalır.
fn render_spans(spans: &[Span], marks: bool) -> String {
    let mut out = String::new();
    let space = |out: &mut String| {
        if !out.is_empty() && !out.ends_with(' ') {
            out.push(' ');
        }
    };
    for span in spans {
        let core = span.text.trim();
        if core.is_empty() {
            if !span.text.is_empty() {
                space(&mut out);
            }
            continue;
        }
        if span.text.starts_with(char::is_whitespace) {
            space(&mut out);
        }
        let words = core.split_whitespace().collect::<Vec<_>>().join(" ");
        // Kod aralığı içeriği kaçırılmaz ve içteki boşlukları korunur; başlık metni (marks kapalı) satır başı kaçırması da almaz.
        let mut piece = if marks && span.mono { code_span(core) } else { escape_inline(&words) };
        if out.is_empty() && marks && !span.mono {
            piece = escape_line_start(&piece);
        }
        if marks {
            if span.strike {
                piece = format!("~~{piece}~~");
            }
            if let Some(url) = &span.link {
                piece = format!("[{piece}]({})", link_target(url));
            }
            let stars = match (span.bold, span.italic) {
                (true, true) => "***",
                (true, false) => "**",
                (false, true) => "*",
                _ => "",
            };
            piece = format!("{stars}{piece}{stars}");
        }
        out.push_str(&piece);
        if span.text.ends_with(char::is_whitespace) {
            out.push(' ');
        }
    }
    out.trim().to_owned()
}

/// Satır içi kod: içindeki en uzun ters tırnak dizisinden bir fazla tırnakla sarılır; kenarda tırnak varsa boşluk eklenir.
fn code_span(text: &str) -> String {
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest + 1);
    let pad = if text.starts_with('`') || text.ends_with('`') { " " } else { "" };
    format!("{fence}{pad}{text}{pad}{fence}")
}
