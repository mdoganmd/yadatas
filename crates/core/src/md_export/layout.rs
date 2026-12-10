//! Sayfa düzeni çözümlemesi (saf geometri, MuPDF yok): çizgili ve hizalı tablolar, satır birleştirme, alıntı ve yatay çizgi.
//! Girdi: `extract`'ın okuduğu ham bloklar (stext sırası) ve sayfadaki ince çizgiler (vektör blokları).
//! Büyük sayfalar için aramalar koordinata göre sıralı dizinlerle sınırlanır (binlerce çizgi, ikinci dereceden tarama yok).
use super::model::{Block, Line, Span};
use std::collections::{HashMap, HashSet};

/// Yatay ince çizgi: `y` orta konumu, `t` kalınlık.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct HLine {
    pub x0: f32,
    pub x1: f32,
    pub y: f32,
    pub t: f32,
}

/// Dikey ince çizgi: `x` orta konumu, `w` kalınlık.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct VLine {
    pub x: f32,
    pub y0: f32,
    pub y1: f32,
    pub w: f32,
}

/// Sayfadaki bir vektör kutusu; `stroked`: çizgi/kenarlık (dolgu arka planı değil).
#[derive(Clone, Copy, Debug)]
pub(crate) struct VectorRect {
    pub bbox: [f32; 4],
    pub stroked: bool,
}

/// Sıralı ince çizgiler: `h` y'ye, `v` x'e göre sıralıdır.
#[derive(Clone, Debug, Default)]
pub(crate) struct Lines {
    pub h: Vec<HLine>,
    pub v: Vec<VLine>,
}

/// Bu kalınlığın altındaki dikdörtgenler çizgi sayılır (pt).
const THIN: f32 = 2.5;
/// Yatay çizgi parçaları bu kadar yakınsa (konum, uç boşluğu) tek çizgi olur.
const SNAP: f32 = 1.5;
/// Bir tablo sütunu ayıran en az boşluk (pt).
const MIN_GUTTER: f32 = 6.;
/// Çizgi yığınında satır yüksekliği üst sınırı (pt).
const MAX_ROW_HEIGHT: f32 = 160.;
/// Hizalı (çizgisiz) tabloda hücre metni üst sınırı (karakter).
const MAX_CELL_CHARS: usize = 60;
/// İki sütunlu hizalı tabloda her hücre bu kadar kısa olmalı (karakter).
const SHORT_CELL_CHARS: usize = 30;
/// Aynı satırda yan yana iki parça arasındaki sütun boşluğu: bundan büyükse ayrı hücre (pt).
const CELL_GAP: f32 = 12.;
/// Aynı satırdaki parçalar (satır içi kod, liste işareti) bu kadar yakınsa tek satır olur (pt).
const INLINE_GAP: f32 = 14.;
/// Blok sonu ile sonraki blok başı arasında bu kadardan (yazı boyutuna oranla) az boşluk varsa aynı paragraftır.
const TIGHT_GAP: f32 = 0.45;
/// Kod blokları arasında bu kadar (yazı boyutuyla çarpılır) boşluk bir blok sayılır: boş satırlı kod.
const CODE_GAP: f32 = 2.2;
/// Alıntı çizgisi ile yazı arasındaki en çok boşluk (pt).
const QUOTE_GAP: f32 = 14.;
/// Yatay çizgi sayfa genişliğinin en az bu oranı kadar uzunsa ayraçtır.
const RULE_MIN_WIDTH: f32 = 0.5;
/// Tablo çizgi yığınında uçtan çizgi atarak yeniden deneme sayısı üst sınırı.
const MAX_TRIMS: usize = 6;
/// Çerçeve (dört kenarlı kutu) kenarlarının köşe toleransı (pt).
const FRAME_TOLERANCE: f32 = 3.;

fn line_text(line: &Line) -> String {
    line.spans.iter().map(|s| s.text.as_str()).collect()
}

fn mid_x(line: &Line) -> f32 {
    (line.bbox[0] + line.bbox[2]) / 2.
}

fn bbox_of(lines: &[Line]) -> [f32; 4] {
    lines.iter().fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |b, l| [b[0].min(l.bbox[0]), b[1].min(l.bbox[1]), b[2].max(l.bbox[2]), b[3].max(l.bbox[3])])
}

fn y0(block: &Block) -> f32 {
    match block {
        Block::Text { bbox, .. } | Block::Table { bbox, .. } | Block::Image { bbox, .. } | Block::Rule { bbox } => bbox[1],
    }
}

/// Bloğu sayfa sırasına (üstten alta) sokar: ilk büyük `y0`'lı bloğun önüne.
fn insert_by_y(blocks: &mut Vec<Block>, block: Block) {
    let at = blocks.iter().position(|b| y0(b) > y0(&block)).unwrap_or(blocks.len());
    blocks.insert(at, block);
}

/// Vektör kutularından yatay ve dikey ince çizgiler; aynı çizgi üzerindeki bitişik parçalar (hücre başına çizilen kenarlıklar) birleşir.
/// Çizgi (stroke) ile çizilmiş kalın dikdörtgen (`re S`) dört kenar çizgisine ayrılır (kutu/ızgara kenarı); dolgu dikdörtgenler sayılmaz.
pub(crate) fn split_lines(vectors: &[VectorRect]) -> Lines {
    let mut h: Vec<HLine> = Vec::new();
    let mut v: Vec<VLine> = Vec::new();
    for vec in vectors {
        let r = vec.bbox;
        let (w, t) = (r[2] - r[0], r[3] - r[1]);
        if t <= THIN && w > t * 3. {
            h.push(HLine { x0: r[0], x1: r[2], y: (r[1] + r[3]) / 2., t });
        } else if w <= 4. && t > w * 3. {
            v.push(VLine { x: (r[0] + r[2]) / 2., y0: r[1], y1: r[3], w });
        } else if vec.stroked && w > THIN && t > THIN {
            // Kenar çizgisinin kalınlığı bilinmez; kutunun kenarları ince çizgi sayılır.
            h.push(HLine { x0: r[0], x1: r[2], y: r[1] + 0.25, t: 0.5 });
            h.push(HLine { x0: r[0], x1: r[2], y: r[3] - 0.25, t: 0.5 });
            v.push(VLine { x: r[0] + 0.25, y0: r[1], y1: r[3], w: 0.5 });
            v.push(VLine { x: r[2] - 0.25, y0: r[1], y1: r[3], w: 0.5 });
        }
    }
    h.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x0.total_cmp(&b.x0)));
    let mut merged: Vec<HLine> = Vec::new();
    for line in h {
        // Sıralı girdi: yalnız `y` farkı 1 pt içindeki son kayıtlar aday.
        let mut found = None;
        for (i, m) in merged.iter().enumerate().rev() {
            if m.y < line.y - 1. {
                break;
            }
            if (m.y - line.y).abs() <= 1. && line.x0 <= m.x1 + SNAP && line.x1 >= m.x0 - SNAP {
                found = Some(i);
                break;
            }
        }
        match found {
            Some(i) => {
                let m = &mut merged[i];
                m.x0 = m.x0.min(line.x0);
                m.x1 = m.x1.max(line.x1);
                m.t = m.t.max(line.t);
            }
            None => merged.push(line),
        }
    }
    v.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y0.total_cmp(&b.y0)));
    let mut merged_v: Vec<VLine> = Vec::new();
    for line in v {
        let mut found = None;
        for (i, m) in merged_v.iter().enumerate().rev() {
            if m.x < line.x - 1. {
                break;
            }
            if (m.x - line.x).abs() <= 1. && line.y0 <= m.y1 + SNAP && line.y1 >= m.y0 - SNAP {
                found = Some(i);
                break;
            }
        }
        match found {
            Some(i) => {
                let m = &mut merged_v[i];
                m.y0 = m.y0.min(line.y0);
                m.y1 = m.y1.max(line.y1);
                m.w = m.w.max(line.w);
            }
            None => merged_v.push(line),
        }
    }
    Lines { h: merged, v: merged_v }
}

/// Bütün düzen adımları sırasıyla: çizgili tablo, hizalı tablo, satır birleştirme, alıntı, yatay çizgi.
pub(crate) fn assemble(blocks: Vec<Block>, lines: &Lines, page_width: f32) -> Vec<Block> {
    let (blocks, regions) = ruled_tables(blocks, lines);
    let blocks = aligned_tables(blocks);
    let mut blocks = merge_lines(blocks);
    let (frame_h, frame_v) = frame_edges(lines, &regions);
    mark_quotes(&mut blocks, lines, &regions, &frame_v);
    add_rules(&mut blocks, lines, &regions, &frame_h, page_width);
    blocks
}

// ---- çizgili tablolar ----

/// Hücre metinleri (satır satır).
type Cells = Vec<Vec<String>>;
/// Tablo bloğu: hücreler ve kutusu.
type Table = (Cells, [f32; 4]);
/// Bulunan tablo: hücreler, içine giren (blok, satır) konumları, bölge.
type Found = (Cells, Vec<(usize, usize)>, [f32; 4]);

/// Aynı genişlikte üst üste dizilmiş (en az 3) yatay çizgi: satır ayırıcıları olan bir tablo adayı.
/// Genişliğe göre kovalanır: her çizgi yalnız komşu kovalardaki gruplarla karşılaştırılır.
fn stacks(h: &[HLine]) -> Vec<Vec<usize>> {
    let bucket = |l: &HLine| ((l.x0 / 4.).floor() as i32, (l.x1 / 4.).floor() as i32);
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut index: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
    // `h` y'ye göre sıralıdır.
    for (i, line) in h.iter().enumerate() {
        let (bx, by) = bucket(line);
        let mut joined = None;
        'search: for dx in -1..=1 {
            for dy in -1..=1 {
                for &g in index.get(&(bx + dx, by + dy)).into_iter().flatten() {
                    let (first, last) = (h[groups[g][0]], h[*groups[g].last().unwrap_or(&groups[g][0])]);
                    if (line.x0 - first.x0).abs() <= 3. && (line.x1 - first.x1).abs() <= 3. && line.y - last.y <= MAX_ROW_HEIGHT && line.y - last.y > 1. {
                        joined = Some(g);
                        break 'search;
                    }
                }
            }
        }
        match joined {
            Some(g) => groups[g].push(i),
            None => {
                index.entry((bx, by)).or_default().push(groups.len());
                groups.push(vec![i]);
            }
        }
    }
    groups.retain(|g| g.len() >= 3 && h[g[0]].x1 - h[g[0]].x0 >= 40.);
    groups
}

/// Sütun aralıkları: satırların `[x0, x1]` aralıkları birleştirilir; aralarında en az `MIN_GUTTER` boşluk olan aralıklar ayrı sütundur.
fn column_ranges(lines: &[&Line]) -> Vec<(f32, f32)> {
    let mut spans: Vec<(f32, f32)> = lines.iter().map(|l| (l.bbox[0], l.bbox[2])).collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut cols: Vec<(f32, f32)> = Vec::new();
    for (x0, x1) in spans {
        match cols.last_mut() {
            Some(last) if x0 < last.1 + MIN_GUTTER => last.1 = last.1.max(x1),
            _ => cols.push((x0, x1)),
        }
    }
    cols
}

/// Hücre metni: hücredeki satırlar (üstten alta, soldan sağa) tek boşlukla birleşir.
fn cell_text(lines: &mut [&Line]) -> String {
    lines.sort_by(|a, b| a.bbox[1].total_cmp(&b.bbox[1]).then(a.bbox[0].total_cmp(&b.bbox[0])));
    lines.iter().map(|l| line_text(l).split_whitespace().collect::<Vec<_>>().join(" ")).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" ")
}

/// Tablo satırlarını sütunlara böler; `fixed`: dikey çizgilerden gelen sütun sınırları (yoksa yazının sütun boşluklarından). Tablo sayılmazsa `None`.
fn grid(rows: Vec<Vec<&Line>>, fixed: Option<&[(f32, f32)]>) -> Option<Cells> {
    let all: Vec<&Line> = rows.iter().flatten().copied().collect();
    let cols = match fixed {
        Some(cols) => cols.to_vec(),
        None => column_ranges(&all),
    };
    if cols.len() < 2 {
        return None;
    }
    let mut out: Cells = Vec::new();
    for row in rows {
        let mut cells: Vec<Vec<&Line>> = vec![Vec::new(); cols.len()];
        for line in row {
            let at = cols.iter().position(|(x0, x1)| line.bbox[0] >= *x0 - 1.5 && line.bbox[2] <= *x1 + 1.5).or_else(|| if fixed.is_some() { None } else { cols.iter().position(|(x0, x1)| mid_x(line) >= *x0 && mid_x(line) <= *x1) })?;
            cells[at].push(line);
        }
        let texts: Vec<String> = cells.into_iter().map(|mut c| cell_text(&mut c)).collect();
        if texts.iter().any(|t| !t.is_empty()) {
            out.push(texts);
        }
    }
    let occupied = out.iter().filter(|r| r.iter().filter(|c| !c.is_empty()).count() >= 2).count();
    (out.len() >= 2 && occupied * 2 >= out.len()).then_some(out)
}

/// Dikey çizgilerden sütun aralıkları: bölgeyi (neredeyse) baştan sona kesen en az 3 çizgi.
fn vline_columns(v: &[VLine], x0: f32, x1: f32, top: f32, bottom: f32) -> Option<Vec<(f32, f32)>> {
    let start = v.partition_point(|l| l.x < x0 - 3.);
    let mut xs: Vec<f32> = Vec::new();
    for l in &v[start..] {
        if l.x > x1 + 3. {
            break;
        }
        if l.y0 <= top + 3. && l.y1 >= bottom - 3. && xs.last().is_none_or(|last| l.x - *last > 3.) {
            xs.push(l.x);
        }
    }
    (xs.len() >= 3).then(|| xs.windows(2).map(|w| (w[0], w[1])).collect())
}

/// Satır dizini: (y0, blok, satır), y0'a göre sıralı.
fn line_index(blocks: &[Block]) -> Vec<(f32, usize, usize)> {
    let mut index: Vec<(f32, usize, usize)> = Vec::new();
    for (bi, block) in blocks.iter().enumerate() {
        if let Block::Text { lines, .. } = block {
            index.extend(lines.iter().enumerate().map(|(li, l)| (l.bbox[1], bi, li)));
        }
    }
    index.sort_by(|a, b| a.0.total_cmp(&b.0));
    index
}

/// Çizgi yığınından tablo kurar. Kurulamazsa uçlardaki (boşluğu geniş olan) çizgi atılıp yeniden denenir (en çok `MAX_TRIMS`, en az 3 çizgi kalmalı).
/// Bir satır bir hücreye yalnız kutusu hücrenin içinde kalıyorsa girer (orta nokta yetmez): taşan başlık ya da paragraf tabloya karışmaz.
fn try_table(blocks: &[Block], index: &[(f32, usize, usize)], lines: &Lines, mut group: Vec<usize>, taken: &HashSet<(usize, usize)>) -> Option<Found> {
    let h = &lines.h;
    for _ in 0..=MAX_TRIMS {
        if group.len() < 3 {
            return None;
        }
        let ys: Vec<f32> = group.iter().map(|i| h[*i].y).collect();
        let (x0, x1) = (h[group[0]].x0, h[group[0]].x1);
        let (top, bottom) = (ys[0], ys[ys.len() - 1]);
        let mut rows: Vec<Vec<&Line>> = vec![Vec::new(); ys.len() - 1];
        let mut members: Vec<(usize, usize)> = Vec::new();
        let first = index.partition_point(|e| e.0 < top - 1.5);
        for &(ly0, bi, li) in &index[first..] {
            if ly0 > bottom {
                break;
            }
            if taken.contains(&(bi, li)) {
                continue;
            }
            let Block::Text { lines: block_lines, .. } = &blocks[bi] else { continue };
            let line = &block_lines[li];
            if line.bbox[1] < top - 1.5 || line.bbox[3] > bottom + 1.5 || line.bbox[0] < x0 - 3. || line.bbox[2] > x1 + 3. {
                continue;
            }
            // Satır yalnız tek bir satır aralığına tamamen sığıyorsa hücreye girer.
            let r = ys.partition_point(|y| *y <= line.bbox[1] + 1.5).saturating_sub(1);
            if r < ys.len() - 1 && line.bbox[3] <= ys[r + 1] + 1.5 {
                rows[r].push(line);
                members.push((bi, li));
            }
        }
        let fixed = vline_columns(&lines.v, x0, x1, top, bottom);
        if let Some(cells) = grid(rows, fixed.as_deref()) {
            return Some((cells, members, [x0, top, x1, bottom]));
        }
        // Uçlardan hangisinin komşu aralığı büyükse o çizgi (ayraç, altçizgi) tablodan değildir.
        if ys[1] - ys[0] >= ys[ys.len() - 1] - ys[ys.len() - 2] {
            group.remove(0);
        } else {
            group.pop();
        }
    }
    None
}

/// Yığını büyük boşluklarla (medyan satır aralığının 2,5 katı ve 45 pt üstü) alt yığınlara böler: tablonun üstündeki ayraç tabloya katılmaz.
fn split_stack(h: &[HLine], group: Vec<usize>) -> Vec<Vec<usize>> {
    let gaps: Vec<f32> = group.windows(2).map(|w| h[w[1]].y - h[w[0]].y).collect();
    let mut sorted = gaps.clone();
    sorted.sort_by(f32::total_cmp);
    let median = sorted[sorted.len() / 2];
    let mut parts: Vec<Vec<usize>> = vec![vec![group[0]]];
    for (i, gap) in gaps.iter().enumerate() {
        if *gap > 2.5 * median && *gap > 45. {
            parts.push(Vec::new());
        }
        if let Some(part) = parts.last_mut() {
            part.push(group[i + 1]);
        }
    }
    parts
}

/// Tablo bölgesindeki satırlar bloklardan çıkar; yerlerine tablo bloğu girer.
fn ruled_tables(blocks: Vec<Block>, lines: &Lines) -> (Vec<Block>, Vec<[f32; 4]>) {
    let index = line_index(&blocks);
    let mut taken: HashMap<(usize, usize), usize> = HashMap::new(); // (blok, satır) → tablo no
    let mut tables: Vec<Table> = Vec::new();
    let mut regions: Vec<[f32; 4]> = Vec::new();
    for stack in stacks(&lines.h) {
        for part in split_stack(&lines.h, stack) {
            let used: HashSet<(usize, usize)> = taken.keys().copied().collect();
            if let Some((cells, members, region)) = try_table(&blocks, &index, lines, part, &used) {
                let no = tables.len();
                taken.extend(members.into_iter().map(|m| (m, no)));
                regions.push(region);
                tables.push((cells, region));
            }
        }
    }
    if tables.is_empty() {
        return (blocks, regions);
    }
    (rebuild(blocks, &taken, tables), regions)
}

/// Alınan satırları bloklardan çıkarır (kalan ardışık satırlar ayrı blok olur); her tablo ilk satırının yerine girer.
fn rebuild(blocks: Vec<Block>, taken: &HashMap<(usize, usize), usize>, tables: Vec<Table>) -> Vec<Block> {
    let mut tables: Vec<Option<Table>> = tables.into_iter().map(Some).collect();
    let mut out: Vec<Block> = Vec::new();
    for (bi, block) in blocks.into_iter().enumerate() {
        let Block::Text { lines, quote, .. } = block else {
            out.push(block);
            continue;
        };
        let mut run: Vec<Line> = Vec::new();
        let flush = |run: &mut Vec<Line>, out: &mut Vec<Block>| {
            if !run.is_empty() {
                let lines = std::mem::take(run);
                out.push(Block::Text { bbox: bbox_of(&lines), lines, quote });
            }
        };
        for (li, line) in lines.into_iter().enumerate() {
            match taken.get(&(bi, li)) {
                None => run.push(line),
                Some(&no) => {
                    flush(&mut run, &mut out);
                    if let Some((rows, bbox)) = tables[no].take() {
                        out.push(Block::Table { rows, bbox });
                    }
                }
            }
        }
        flush(&mut run, &mut out);
    }
    out
}

// ---- hizalı (çizgisiz) tablolar ----

fn is_marker_only(text: &str) -> bool {
    let t = text.trim();
    let digits = t.trim_end_matches(['.', ')']).chars().all(|c| c.is_ascii_digit());
    t.chars().count() <= 1 || (digits && t.ends_with(['.', ')'])) || t.chars().all(|c| "•◦▪‣·–-*☐☑☒✓✔".contains(c))
}

/// Sayı/tarih/ölçü gibi hücre: en az bir rakam, harf en çok 3 (birim), gerisi sayı noktalaması.
fn numeric_like(cell: &str) -> bool {
    let t = cell.trim();
    t.chars().any(|c| c.is_ascii_digit()) && t.chars().filter(|c| c.is_alphabetic()).count() <= 3 && t.chars().all(|c| c.is_ascii_digit() || c.is_alphabetic() || ".,:/-%+₺$€ ".contains(c))
}

/// Çizgisiz tablo sayılır: en az 3 sütun, ya da 2 sütunda bütün hücreler kısa ve gövde hücreleri sayı/tarih benzeri bir sütun var
/// (senkron iki sütunlu düzyazı tablo değildir).
fn plausible_borderless(cells: &Cells) -> bool {
    let cols = cells.first().map_or(0, Vec::len);
    if cols >= 3 {
        return true;
    }
    if cols < 2 || cells.iter().flatten().any(|c| c.chars().count() > SHORT_CELL_CHARS) {
        return false;
    }
    (0..cols).any(|c| cells.len() > 2 && cells[1..].iter().all(|r| numeric_like(&r[c])))
}

/// Aynı taban çizgisindeki tek satırlık hücrelerden oluşan en az 3 satırlık, sütunları hizalı bölüm tablodur.
fn aligned_tables(blocks: Vec<Block>) -> Vec<Block> {
    struct Row {
        cells: Vec<(usize, usize)>, // (blok, satır), soldan sağa
        top: f32,
        bottom: f32,
    }
    let mut all: Vec<(usize, usize)> = Vec::new();
    for (bi, block) in blocks.iter().enumerate() {
        if let Block::Text { lines, .. } = block {
            all.extend((0..lines.len()).map(|li| (bi, li)));
        }
    }
    let at = |(b, l): (usize, usize)| -> &Line {
        match &blocks[b] {
            Block::Text { lines, .. } => &lines[l],
            _ => unreachable!(),
        }
    };
    all.sort_by(|a, b| at(*a).bbox[1].total_cmp(&at(*b).bbox[1]).then(at(*a).bbox[0].total_cmp(&at(*b).bbox[0])));
    // Taban çizgisine göre satırlar.
    let mut rows: Vec<Row> = Vec::new();
    let mut qualifies: Vec<bool> = Vec::new();
    for pos in all {
        let line = at(pos);
        match rows.last_mut() {
            Some(r) if (line.bbox[1] - r.top).abs() <= 2.5 && (line.bbox[3] - r.bottom).abs() <= 3. => r.cells.push(pos),
            _ => rows.push(Row { cells: vec![pos], top: line.bbox[1], bottom: line.bbox[3] }),
        }
    }
    for r in &mut rows {
        r.cells.sort_by(|a, b| at(*a).bbox[0].total_cmp(&at(*b).bbox[0]));
    }
    for r in &rows {
        let lines: Vec<&Line> = r.cells.iter().map(|p| at(*p)).collect();
        let gaps_ok = lines.windows(2).all(|w| w[1].bbox[0] - w[0].bbox[2] >= CELL_GAP);
        let short = lines.iter().all(|l| line_text(l).trim().chars().count() <= MAX_CELL_CHARS);
        let first_text = line_text(lines[0]);
        qualifies.push(lines.len() >= 2 && gaps_ok && short && !is_marker_only(&first_text));
    }
    let aligned = |a: &Row, b: &Row| -> bool {
        a.cells.len() == b.cells.len()
            && a.cells.iter().zip(&b.cells).all(|(x, y)| {
                let (p, q) = (at(*x), at(*y));
                (p.bbox[0] - q.bbox[0]).abs() <= 3. || (p.bbox[2] - q.bbox[2]).abs() <= 3. || (mid_x(p) - mid_x(q)).abs() <= 3.
            })
    };
    let mut taken: HashMap<(usize, usize), usize> = HashMap::new();
    let mut tables: Vec<Table> = Vec::new();
    let mut i = 0;
    while i < rows.len() {
        if !qualifies[i] {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        while j < rows.len() && qualifies[j] && aligned(&rows[i], &rows[j]) && rows[j].top - rows[j - 1].bottom <= 1.5 * (rows[j - 1].bottom - rows[j - 1].top) {
            j += 1;
        }
        if j - i >= 3 {
            let mut cells: Cells = Vec::new();
            let mut bbox = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
            let no = tables.len();
            let mut members: Vec<(usize, usize)> = Vec::new();
            for r in &rows[i..j] {
                let mut texts = Vec::new();
                for p in &r.cells {
                    let l = at(*p);
                    texts.push(line_text(l).split_whitespace().collect::<Vec<_>>().join(" "));
                    members.push(*p);
                    bbox = [bbox[0].min(l.bbox[0]), bbox[1].min(l.bbox[1]), bbox[2].max(l.bbox[2]), bbox[3].max(l.bbox[3])];
                }
                cells.push(texts);
            }
            if plausible_borderless(&cells) {
                taken.extend(members.into_iter().map(|m| (m, no)));
                tables.push((cells, bbox));
            }
        }
        i = j.max(i + 1);
    }
    if tables.is_empty() {
        return blocks;
    }
    rebuild(blocks, &taken, tables)
}

// ---- satır birleştirme ----

fn union(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

fn same_style(a: &Span, b: &Span) -> bool {
    a.bold == b.bold && a.italic == b.italic && a.link == b.link && a.mono == b.mono && a.strike == b.strike && (a.size - b.size).abs() < 0.5
}

fn append_line(a: &mut Line, b: Line) {
    let gap = b.bbox[0] - a.bbox[2];
    let joined = a.spans.last().is_some_and(|s| s.text.ends_with(char::is_whitespace)) || b.spans.first().is_some_and(|s| s.text.starts_with(char::is_whitespace));
    let mut spans = b.spans.into_iter();
    if gap > 1.5 && !joined {
        if let Some(last) = a.spans.last_mut() {
            last.text.push(' ');
        }
    }
    for span in spans.by_ref() {
        match a.spans.last_mut() {
            Some(last) if same_style(last, &span) => last.text.push_str(&span.text),
            _ => a.spans.push(span),
        }
    }
    a.bbox = union(a.bbox, b.bbox);
}

fn font_size(line: &Line) -> f32 {
    line.spans.iter().map(|s| s.size).fold(0., f32::max).max(1.)
}

/// Aynı taban çizgisinde yan yana kalan parçalar (satır içi kod, liste işareti + metin) tek satır olur; tek paragrafın bölündüğü bitişik bloklar birleşir.
/// Birleşen bloğun ilk satırı `block_break` ile işaretlenir: orijinal blok sınırında tire birleştirmesi yapılmaz.
fn merge_lines(blocks: Vec<Block>) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    for block in blocks {
        let Block::Text { lines, quote, .. } = block else {
            out.push(block);
            continue;
        };
        let mut lines = lines.into_iter().peekable();
        // Önceki bloğun son satırıyla aynı taban çizgisinde başlıyorsa ya da sıkı aralıklı devam ediyorsa onunla birleşir.
        let mut joined_block = false;
        if let (Some(Block::Text { lines: prev, quote: prev_quote, .. }), Some(first)) = (out.last_mut(), lines.peek()) {
            if let Some(last) = prev.last() {
                let same_row = (first.bbox[1] - last.bbox[1]).abs() <= 2. && (first.bbox[3] - last.bbox[3]).abs() <= 3. && first.bbox[0] >= last.bbox[2] - 1. && first.bbox[0] - last.bbox[2] <= INLINE_GAP;
                let gap = first.bbox[1] - last.bbox[3];
                let tight = gap >= -1. && gap <= TIGHT_GAP * font_size(last).min(font_size(first)) && (first.bbox[0] - prev[0].bbox[0]).abs() <= 2.;
                // Ardışık kod blokları (aradaki boş satırlarla) tek kod bloğudur.
                let code = is_code_block(prev) && lines.peek().is_some_and(|l| is_code_block(std::slice::from_ref(l))) && gap >= -1. && gap <= CODE_GAP * font_size(last);
                joined_block = (same_row || tight || code) && *prev_quote == quote;
            }
        }
        if joined_block {
            if let Some(Block::Text { lines: prev, bbox, .. }) = out.last_mut() {
                let mut first = true;
                for mut line in lines {
                    if first {
                        line.block_break = true;
                        first = false;
                    }
                    push_line(prev, line);
                }
                *bbox = bbox_of(prev);
            }
        } else {
            let mut kept: Vec<Line> = Vec::new();
            for line in lines {
                push_line(&mut kept, line);
            }
            out.push(Block::Text { bbox: bbox_of(&kept), lines: kept, quote });
        }
    }
    out
}

/// Satırı ekler; öncekiyle aynı taban çizgisinde bitişikse ona katar.
fn push_line(lines: &mut Vec<Line>, line: Line) {
    if let Some(last) = lines.last_mut() {
        let same_row = (line.bbox[1] - last.bbox[1]).abs() <= 2. && (line.bbox[3] - last.bbox[3]).abs() <= 3. && line.bbox[0] >= last.bbox[2] - 1. && line.bbox[0] - last.bbox[2] <= INLINE_GAP;
        if same_row {
            append_line(last, line);
            return;
        }
    }
    lines.push(line);
}

// ---- çerçeve, alıntı, yatay çizgi ----

/// Dört kenarlı kutunun (dikdörtgen ya da dört ayrı çizgi) kenarları: (yatay çizgi no → çerçeve mi, dikey çizgi no → çerçeve mi).
/// Tablo bölgelerindeki çizgiler çerçeve sayılmaz. Kovalarla aranır: kenar çifti başına sabit işlem.
fn frame_edges(lines: &Lines, regions: &[[f32; 4]]) -> (Vec<bool>, Vec<bool>) {
    let (h, v) = (&lines.h, &lines.v);
    let mut frame_h = vec![false; h.len()];
    let mut frame_v = vec![false; v.len()];
    let in_region = |x0: f32, x1: f32, y0: f32, y1: f32| regions.iter().any(|r| x0 >= r[0] - 3. && x1 <= r[2] + 3. && y0 >= r[1] - 3. && y1 <= r[3] + 3.);
    let key = |x: f32| (x / 4.).floor() as i32;
    let mut h_by_left: HashMap<i32, Vec<usize>> = HashMap::new();
    for (i, l) in h.iter().enumerate() {
        h_by_left.entry(key(l.x0)).or_default().push(i);
    }
    let mut v_by_x: HashMap<i32, Vec<usize>> = HashMap::new();
    for (i, l) in v.iter().enumerate() {
        v_by_x.entry(key(l.x)).or_default().push(i);
    }
    let find_v = |x: f32, top: f32, bottom: f32| -> Option<usize> {
        (-1..=1).flat_map(|d| v_by_x.get(&(key(x) + d)).into_iter().flatten()).copied().find(|&i| (v[i].x - x).abs() <= FRAME_TOLERANCE && v[i].y0 <= top + FRAME_TOLERANCE && v[i].y1 >= bottom - FRAME_TOLERANCE)
    };
    for (a, top) in h.iter().enumerate() {
        for &b in (-1..=1).flat_map(|d| h_by_left.get(&(key(top.x0) + d)).into_iter().flatten()) {
            let bottom = &h[b];
            if bottom.y - top.y < 8. || (bottom.x0 - top.x0).abs() > FRAME_TOLERANCE || (bottom.x1 - top.x1).abs() > FRAME_TOLERANCE || in_region(top.x0, top.x1, top.y, bottom.y) {
                continue;
            }
            if let (Some(l), Some(r)) = (find_v(top.x0, top.y, bottom.y), find_v(top.x1, top.y, bottom.y)) {
                frame_h[a] = true;
                frame_h[b] = true;
                frame_v[l] = true;
                frame_v[r] = true;
            }
        }
    }
    (frame_h, frame_v)
}

fn is_code_block(lines: &[Line]) -> bool {
    lines.iter().flat_map(|l| l.spans.iter()).filter(|s| !s.text.trim().is_empty()).all(|s| s.mono)
}

/// Solunda (en çok `QUOTE_GAP` pt) bloğun çoğuna yayılan dikey çizgi olan metin bloğu alıntıdır; kod blokları, tablo çizgileri ve çerçeve kenarları sayılmaz.
fn mark_quotes(blocks: &mut [Block], lines: &Lines, regions: &[[f32; 4]], frame_v: &[bool]) {
    let v = &lines.v;
    for block in blocks {
        let Block::Text { lines: text, bbox, quote } = block else { continue };
        if is_code_block(text) {
            continue;
        }
        let height = bbox[3] - bbox[1];
        // `v` x'e göre sıralı: yalnız bloğun solundaki dar pencere taranır.
        let start = v.partition_point(|l| l.x < bbox[0] - QUOTE_GAP - 3.);
        *quote = v[start..]
            .iter()
            .enumerate()
            .take_while(|(_, l)| l.x <= bbox[0] + 1.)
            .any(|(k, l)| {
                let overlap = l.y1.min(bbox[3]) - l.y0.max(bbox[1]);
                let inside_table = regions.iter().any(|r| l.x >= r[0] - 3. && l.x <= r[2] + 3. && l.y0 >= r[1] - 3. && l.y1 <= r[3] + 3.);
                !frame_v[start + k] && !inside_table && bbox[0] - (l.x + l.w / 2.) <= QUOTE_GAP && overlap >= 0.6 * height
            });
    }
}

/// Tablo yığınına ve çerçeveye girmeyen, sayfa genişliğinin yarısından uzun, üstünden hiçbir yazı geçmeyen ince yatay çizgi,
/// iki içerik bloğunun ARASINDAysa ayraçtır (ilk bloktan önce ya da son bloktan sonra değil).
fn add_rules(blocks: &mut Vec<Block>, lines: &Lines, regions: &[[f32; 4]], frame_h: &[bool], page_width: f32) {
    let mut rules: Vec<Block> = Vec::new();
    for (k, l) in lines.h.iter().enumerate() {
        if frame_h[k] || l.x1 - l.x0 < RULE_MIN_WIDTH * page_width {
            continue;
        }
        if regions.iter().any(|r| l.y >= r[1] - 1. && l.y <= r[3] + 1. && l.x0 >= r[0] - 3. && l.x1 <= r[2] + 3.) {
            continue;
        }
        let (mut above, mut below, mut crossed) = (false, false, false);
        for b in blocks.iter() {
            let (top, bottom, x0, x1) = match b {
                Block::Text { bbox, .. } | Block::Image { bbox, .. } | Block::Table { bbox, .. } => (bbox[1], bbox[3], bbox[0], bbox[2]),
                Block::Rule { .. } => continue,
            };
            if bottom <= l.y + 1. {
                above = true;
            }
            if top >= l.y - 1. {
                below = true;
            }
            if l.x1 <= x0 || l.x0 >= x1 || l.y < top - 1. || l.y > bottom + 1. {
                continue;
            }
            // Blok kutusu çizgiyi içeriyor: yazı satırının üstünden ya da resmin/tablonun içinden mi geçiyor?
            crossed |= match b {
                Block::Text { lines, .. } => lines.iter().any(|t| l.y >= t.bbox[1] - 1. && l.y <= t.bbox[3] + 1. && l.x1 > t.bbox[0] && l.x0 < t.bbox[2]),
                _ => true,
            };
        }
        if above && below && !crossed {
            rules.push(Block::Rule { bbox: [l.x0, l.y - 0.5, l.x1, l.y + 0.5] });
        }
    }
    for rule in rules {
        insert_by_y(blocks, rule);
    }
}
