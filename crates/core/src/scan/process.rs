//! Tara: perspektif düzeltme, döndürme, gölge giderme, parlaklık/kontrast, renk kipi ve sayfa boyutu.
use super::detect::{full_quad, Quad};
use image::{imageops, GrayImage, RgbImage};
use imageproc::geometric_transformations::Projection;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ColorMode {
    Color,
    Gray,
    Bw,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ScanSize {
    Own,
    A4,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Adjust {
    pub rotation: u16,
    pub color: ColorMode,
    pub brightness: i8,
    pub contrast: i8,
    pub shadow: bool,
    pub size: ScanSize,
}

pub enum PageImage {
    Rgb(RgbImage),
    Gray(GrayImage),
    /// Yalnız 0 / 255.
    Bw(GrayImage),
}

const A4_PT: (f32, f32) = (595.276, 841.89);
const MM_PT: f32 = 72.0 / 25.4;
/// Kendi boyutu: uzun kenar bu aralığa (mm) sıkıştırılır.
const OWN_MIN_MM: f32 = 100.0;
const OWN_MAX_MM: f32 = 1189.0;

fn dist(a: (f32, f32), b: (f32, f32)) -> f32 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

/// En = üst ve alt kenar ortalaması, boy = sol ve sağ kenar ortalaması (tam boyut pikseli).
pub fn warp_size(q: &Quad) -> (u32, u32) {
    let p = &q.0;
    let w = (dist(p[0], p[1]) + dist(p[3], p[2])) / 2.0;
    let h = (dist(p[0], p[3]) + dist(p[1], p[2])) / 2.0;
    // `as u32` NaN'ı 0'a doyurur; en az 1 px.
    ((w.round() as u32).max(1), (h.round() as u32).max(1))
}

/// Köşe koordinatı için makul sınır (px); ötesi çözücüyü ve tam sayı dönüşümlerini bozar.
const COORD_LIMIT: f32 = 1e8;

fn coord_ok(v: f32) -> bool {
    v.is_finite() && v.abs() < COORD_LIMIT
}

/// Geçersiz (sonlu olmayan ya da aşırı büyük) dörtgen yerine tüm fotoğraf; `full` = yönlü tam boyut.
pub fn effective_quad(q: &Quad, full: (u32, u32)) -> Quad {
    if q.0.iter().all(|p| coord_ok(p.0) && coord_ok(p.1)) {
        *q
    } else {
        full_quad(full.0.max(1), full.1.max(1))
    }
}

/// Saat yönünde çeyrek dönüş sayısı; 0/90/180/270 dışı değerler 0 sayılır.
fn rot_steps(rotation: u16) -> usize {
    if rotation.is_multiple_of(90) {
        usize::from(rotation / 90 % 4)
    } else {
        0
    }
}

/// Dörtgenin düzeltilmiş boyutu döndürmeden sonra; sayfa boyutu bundan hesaplanır (küçültmeden etkilenmez).
fn rotated_size(q: &Quad, a: &Adjust) -> (u32, u32) {
    let (w, h) = warp_size(q);
    if rot_steps(a.rotation) % 2 == 1 {
        (h, w)
    } else {
        (w, h)
    }
}

/// Sayfa boyutu ve görüntü yerleşimi, kırpılmamış düzeltilmiş ölçüden. `full`: yönlü tam boyut
/// (geçersiz dörtgende `render_page` ile aynı geri dönüş: tüm fotoğraf).
pub fn page_size_pt_for(q: &Quad, a: &Adjust, full: (u32, u32)) -> ((f32, f32), (f32, f32, f32, f32)) {
    let (w, h) = rotated_size(&effective_quad(q, full), a);
    page_size_pt(w, h, a.size)
}

/// Dönüş: (sayfa w,h pt), (görüntü x,y,w,h pt).
pub fn page_size_pt(img_w: u32, img_h: u32, size: ScanSize) -> ((f32, f32), (f32, f32, f32, f32)) {
    let (iw, ih) = (img_w.max(1) as f32, img_h.max(1) as f32);
    match size {
        ScanSize::Own => {
            let (mut w, mut h) = (iw * 72.0 / 300.0, ih * 72.0 / 300.0);
            let long = w.max(h);
            let k = long.clamp(OWN_MIN_MM * MM_PT, OWN_MAX_MM * MM_PT) / long;
            w *= k;
            h *= k;
            ((w, h), (0.0, 0.0, w, h))
        }
        ScanSize::A4 => {
            let (pw, ph) = if iw > ih { (A4_PT.1, A4_PT.0) } else { A4_PT };
            let k = (pw / iw).min(ph / ih);
            let (w, h) = (iw * k, ih * k);
            ((pw, ph), ((pw - w) / 2.0, (ph - h) / 2.0, w, h))
        }
    }
}

/// Hedef dikdörtgenin her pikselini dörtgenin kaynaktaki karşılığından çift doğrusal örnekler;
/// `src` küçültülmüş olabilir (`scale`: kaynak pikseli / tam boyut pikseli, eksen başına, sonlu ve > 0).
/// Döndürme hedef köşelerin permütasyonuyla yapılır (ayrı döndürme kopyası yok): dörtgen köşesi `i`,
/// çıktı köşesi `(i + k) % 4`'e gider.
fn warp(src: &RgbImage, scale: (f32, f32), q: &Quad, k: usize, ow: u32, oh: u32) -> RgbImage {
    let (sw, sh) = src.dimensions();
    let (fw, fh) = (ow as f32, oh as f32);
    let dst = [(0.0, 0.0), (fw, 0.0), (fw, fh), (0.0, fh)];
    let rect = [(0.0, 0.0), (sw as f32, 0.0), (sw as f32, sh as f32), (0.0, sh as f32)];
    let sq = q.0.map(|(x, y)| (x * scale.0, y * scale.1));
    // Çözücü sonlu olmayan girdide sonsuza kadar döner; geçersizse tüm kaynak.
    let sq = if sq.iter().all(|p| coord_ok(p.0) && coord_ok(p.1)) { sq } else { rect };
    let perm = |c: [(f32, f32); 4]| std::array::from_fn::<_, 4, _>(|j| c[(j + 4 - k) % 4]);
    let proj = Projection::from_control_points(dst, perm(sq))
        .or_else(|| Projection::from_control_points(dst, perm(rect)))
        .unwrap_or_else(|| Projection::scale(1.0, 1.0));
    let raw = src.as_raw();
    let at = |x: i64, y: i64, c: usize| -> f32 {
        let (x, y) = (x.clamp(0, i64::from(sw) - 1) as usize, y.clamp(0, i64::from(sh) - 1) as usize);
        f32::from(raw[(y * sw as usize + x) * 3 + c])
    };
    let mut out = RgbImage::new(ow, oh);
    for y in 0..oh {
        for x in 0..ow {
            let (u, v) = proj * (x as f32 + 0.5, y as f32 + 0.5);
            // Kayan noktada sınırla: büyük değerde `as i64` doyar, `x0 + 1` taşardı (NaN 0 olur).
            let (u, v) = ((u - 0.5).clamp(-1.0, sw as f32), (v - 0.5).clamp(-1.0, sh as f32));
            let (x0, y0) = (u.floor(), v.floor());
            let (fx, fy) = (u - x0, v - y0);
            let (x0, y0) = (x0 as i64, y0 as i64);
            let px = out.get_pixel_mut(x, y);
            for c in 0..3 {
                let top = at(x0, y0, c) * (1.0 - fx) + at(x0 + 1, y0, c) * fx;
                let bot = at(x0, y0 + 1, c) * (1.0 - fx) + at(x0 + 1, y0 + 1, c) * fx;
                px.0[c] = (top * (1.0 - fy) + bot * fy + 0.5) as u8;
            }
        }
    }
    out
}

#[derive(Clone, Copy)]
enum Op {
    Max,
    Min,
    Mean,
}

/// Ayrılabilir pencere süzgeci, küçük görüntü içindir.
fn filter_axis(data: &mut [f32], w: usize, h: usize, r: usize, horizontal: bool, op: Op) {
    let src = data.to_vec();
    let (len, lines) = if horizontal { (w, h) } else { (h, w) };
    let idx = |line: usize, i: usize| if horizontal { line * w + i } else { i * w + line };
    for line in 0..lines {
        for i in 0..len {
            let (a, b) = (i.saturating_sub(r), (i + r).min(len - 1));
            let it = (a..=b).map(|j| src[idx(line, j)]);
            data[idx(line, i)] = match op {
                Op::Max => it.fold(0.0, f32::max),
                Op::Min => it.fold(f32::MAX, f32::min),
                Op::Mean => it.sum::<f32>() / (b - a + 1) as f32,
            };
        }
    }
}

/// Arka plan tahmini: küçük kopyada kapama (en büyük, sonra en küçük değer süzgeci; metni siler, sert
/// gölge kenarını yerinde tutar) ve hafif bulanıklık; sonra bölme. Kazanç en çok 2×: tahmin, kanalın
/// kendi %90'lık düzeyinin yarısının altına inemez (kart, renkli blok, koyu zemin beyaza açılmaz).
/// Bellek: yalnız küçük kopya; tam boyutlu ek görüntü yok.
fn remove_shadow(img: &mut RgbImage) {
    let (w, h) = img.dimensions();
    let k = (96.0 / w.max(h) as f32).min(1.0);
    let (sw, sh) = (((w as f32 * k).round() as u32).max(1), ((h as f32 * k).round() as u32).max(1));
    let small = imageops::thumbnail(img, sw, sh);
    let r = (sw.max(sh) as usize / 16).max(2);
    let (swu, shu) = (sw as usize, sh as usize);
    let mut bg: [Vec<f32>; 3] = std::array::from_fn(|c| small.pixels().map(|p| f32::from(p.0[c])).collect());
    let mut floor = [0f32; 3];
    for (ch, fl) in bg.iter_mut().zip(floor.iter_mut()) {
        for (op, rr) in [(Op::Max, r), (Op::Min, r), (Op::Mean, (r / 2).max(1))] {
            for horizontal in [true, false] {
                filter_axis(ch, swu, shu, rr, horizontal, op);
            }
        }
        let mut sorted = ch.clone();
        sorted.sort_by(f32::total_cmp);
        *fl = (0.5 * sorted[sorted.len() * 9 / 10]).max(1.0);
    }
    let (kx, ky) = (sw as f32 / w as f32, sh as f32 / h as f32);
    for y in 0..h {
        let v = ((y as f32 + 0.5) * ky - 0.5).clamp(0.0, (shu - 1) as f32);
        let (y0, fy) = (v.floor() as usize, v.fract());
        let y1 = (y0 + 1).min(shu - 1);
        for x in 0..w {
            let u = ((x as f32 + 0.5) * kx - 0.5).clamp(0.0, (swu - 1) as f32);
            let (x0, fx) = (u.floor() as usize, u.fract());
            let x1 = (x0 + 1).min(swu - 1);
            let px = img.get_pixel_mut(x, y);
            for (c, b) in bg.iter().enumerate() {
                let top = b[y0 * swu + x0] * (1.0 - fx) + b[y0 * swu + x1] * fx;
                let bot = b[y1 * swu + x0] * (1.0 - fx) + b[y1 * swu + x1] * fx;
                let est = (top * (1.0 - fy) + bot * fy).max(floor[c]);
                px.0[c] = (f32::from(px.0[c]) * 255.0 / est + 0.5).min(255.0) as u8;
            }
        }
    }
}

/// −50…+50, 0 = özdeşlik. Kontrast orta gri etrafında (×0,5…×1,5), parlaklık ±64.
fn brightness_contrast(img: &mut RgbImage, brightness: i8, contrast: i8) {
    if brightness == 0 && contrast == 0 {
        return;
    }
    let c = 1.0 + f32::from(contrast.clamp(-50, 50)) / 100.0;
    let b = f32::from(brightness.clamp(-50, 50)) * 1.28;
    let lut: Vec<u8> = (0..=255u32).map(|v| ((v as f32 - 128.0) * c + 128.0 + b).round().clamp(0.0, 255.0) as u8).collect();
    for p in img.pixels_mut() {
        for v in p.0.iter_mut() {
            *v = lut[usize::from(*v)];
        }
    }
}

/// Bundan koyu piksel (yerel ortalamadan bağımsız) hep siyah: geniş koyu alanlar içi dolu kalır.
const BW_DARK_CUTOFF: u64 = 60;

/// Uyarlamalı eşik: siyah, `v + ofset < oran × yerel ortalama` ya da `v < 60`. Oran 0,90 ± 0,10
/// (parlaklık +50 → 0,80: daha az siyah), ofset 6 ± 6 (kontrast +50 → 12: daha sıkı kesim).
/// Kayan pencere toplamı (u64); bellek yalnız bir satır, 6000×6000'de taşma ve büyük integral görüntüsü yok.
pub(super) fn adaptive_threshold(g: &GrayImage, brightness: i8, contrast: i8) -> GrayImage {
    let ratio_milli = (900 - i64::from(brightness.clamp(-50, 50)) * 2) as u64;
    let offset = (6 + i64::from(contrast.clamp(-50, 50)) * 6 / 50) as u64;
    let (w, h) = g.dimensions();
    let (wu, hu) = (w as usize, h as usize);
    let r = (wu.max(hu) / 16).max(7);
    let raw = g.as_raw();
    let mut out = GrayImage::new(w, h);
    let mut col = vec![0u64; wu];
    let add = |col: &mut [u64], y: usize, sign: i64| {
        for (c, &v) in col.iter_mut().zip(&raw[y * wu..(y + 1) * wu]) {
            *c = (*c as i64 + sign * i64::from(v)) as u64;
        }
    };
    // Pencere satırları [y-r, y+r]; başlangıçta [0, r].
    for y in 0..r.min(hu - 1) + 1 {
        add(&mut col, y, 1);
    }
    for y in 0..hu {
        if y > 0 {
            if y + r < hu {
                add(&mut col, y + r, 1);
            }
            if y > r {
                add(&mut col, y - r - 1, -1);
            }
        }
        let rows = ((y + r).min(hu - 1) - y.saturating_sub(r) + 1) as u64;
        // Yatay kayan toplam, pencere [x-r, x+r].
        let mut sum: u64 = col[..(r + 1).min(wu)].iter().sum();
        for x in 0..wu {
            if x > 0 {
                if x + r < wu {
                    sum += col[x + r];
                }
                if x > r {
                    sum -= col[x - r - 1];
                }
            }
            let cnt = ((x + r).min(wu - 1) - x.saturating_sub(r) + 1) as u64 * rows;
            let v = u64::from(raw[y * wu + x]);
            let black = v < BW_DARK_CUTOFF || (v + offset) * 1000 * cnt < sum * ratio_milli;
            out.as_mut()[y * wu + x] = if black { 0 } else { 255 };
        }
    }
    out
}

fn sane_scale(s: (f32, f32)) -> (f32, f32) {
    let ok = |v: f32| v.is_finite() && v > 0.0;
    (if ok(s.0) { s.0 } else { 1.0 }, if ok(s.1) { s.1 } else { 1.0 })
}

/// Sıra: perspektif + döndürme (tek geçiş), gölge, parlaklık/kontrast, renk kipi. Çıktı uzun kenarı
/// `max_edge`'i aşmaz (yukarı ölçeklenmez). `src_scale`: kaynak pikseli / yönlü tam boyut pikseli, eksen başına.
/// Siyah-beyazda parlaklık/kontrast eşiği kaydırır (LUT uygulanmaz).
pub fn render_page(src: &RgbImage, src_scale: (f32, f32), q: &Quad, a: &Adjust, max_edge: u32) -> PageImage {
    let scale = sane_scale(src_scale);
    let q = effective_quad(q, ((src.width() as f32 / scale.0) as u32, (src.height() as f32 / scale.1) as u32));
    let (rw, rh) = rotated_size(&q, a);
    let k = (max_edge.max(1) as f32 / rw.max(rh) as f32).min(1.0);
    let (ow, oh) = (((rw as f32 * k).round() as u32).max(1), ((rh as f32 * k).round() as u32).max(1));
    let mut img = warp(src, scale, &q, rot_steps(a.rotation), ow, oh);
    if a.shadow {
        remove_shadow(&mut img);
    }
    match a.color {
        ColorMode::Color => {
            brightness_contrast(&mut img, a.brightness, a.contrast);
            PageImage::Rgb(img)
        }
        ColorMode::Gray => {
            brightness_contrast(&mut img, a.brightness, a.contrast);
            PageImage::Gray(imageops::grayscale(&img))
        }
        ColorMode::Bw => {
            let g = imageops::grayscale(&img);
            drop(img);
            PageImage::Bw(adaptive_threshold(&g, a.brightness, a.contrast))
        }
    }
}
