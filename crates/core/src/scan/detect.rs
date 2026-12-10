//! Tara: fotoğrafta belge köşelerini bulma (Canny kenarları, dışbükey gövde, dörtgen yaklaştırma).
use image::{imageops, GrayImage, Luma, RgbImage};
use imageproc::contours::{find_contours, BorderType};
use imageproc::edges::canny;
use imageproc::geometry::{contour_area, convex_hull};
use imageproc::morphology::dilate;
use imageproc::distance_transform::Norm;

/// Sol üst, sağ üst, sağ alt, sol alt; yönlü tam boyut pikselinde.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quad(pub [(f32, f32); 4]);

/// Bulma bu uzun kenara küçültülmüş kopyada yapılır (hız).
const DETECT_EDGE: u32 = 600;
/// Bundan küçük görüntüde Canny anlamsızdır.
const MIN_SIDE: u32 = 24;

pub fn full_quad(w: u32, h: u32) -> Quad {
    let (w, h) = (w as f32, h as f32);
    Quad([(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)])
}

fn area(p: &[(f32, f32); 4]) -> f64 {
    let mut s = 0.0f64;
    for i in 0..4 {
        let (a, b) = (p[i], p[(i + 1) % 4]);
        s += f64::from(a.0) * f64::from(b.1) - f64::from(b.0) * f64::from(a.1);
    }
    s.abs() / 2.0
}

/// Dışbükey, saat yönünde (TL, TR, BR, BL; bütün dönüşler aynı yönde olduğundan kendini kesmez),
/// fotoğraf içinde, alanı > %5.
pub fn quad_valid(q: &Quad, w: u32, h: u32) -> bool {
    let p = &q.0;
    if p.iter().any(|&(x, y)| !x.is_finite() || !y.is_finite() || x < 0.0 || y < 0.0 || x > w as f32 || y > h as f32) {
        return false;
    }
    for i in 0..4 {
        let (a, b, c) = (p[i], p[(i + 1) % 4], p[(i + 2) % 4]);
        // Görüntü koordinatında (y aşağı) saat yönü = pozitif çapraz çarpım.
        if f64::from(b.0 - a.0) * f64::from(c.1 - b.1) - f64::from(b.1 - a.1) * f64::from(c.0 - b.0) <= 0.0 {
            return false;
        }
    }
    area(p) > 0.05 * f64::from(w) * f64::from(h)
}

/// Dışbükey gövdenin 16 yöndeki uç noktalarından alanı en büyük dört nokta; saat yönünde,
/// ilk nokta toplamı en küçük (sol üst) köşe. Eğik sayfada x+y / x-y uçları yanlış köşe seçer.
fn order(hull: &[(f32, f32)]) -> Option<[(f32, f32); 4]> {
    let mut ext: Vec<(f32, f32)> = Vec::with_capacity(16);
    for j in 0..16 {
        let (s, c) = (j as f32 * std::f32::consts::PI / 8.0).sin_cos();
        let dot = |p: &(f32, f32)| p.0 * c + p.1 * s;
        let p = hull.iter().copied().max_by(|a, b| dot(a).total_cmp(&dot(b)))?;
        if ext.last() != Some(&p) {
            ext.push(p);
        }
    }
    if ext.len() > 1 && ext.first() == ext.last() {
        ext.pop();
    }
    let n = ext.len();
    let mut best: Option<([(f32, f32); 4], f64)> = None;
    for i in 0..n {
        for j in i + 1..n {
            for k in j + 1..n {
                for l in k + 1..n {
                    let q = [ext[i], ext[j], ext[k], ext[l]];
                    let a = area(&q);
                    if best.is_none_or(|(_, ba)| a > ba) {
                        best = Some((q, a));
                    }
                }
            }
        }
    }
    // Uçlar artan yön açısıyla dizili: y aşağı koordinatta bu zaten saat yönüdür.
    let (mut q, _) = best?;
    let tl = (0..4).min_by(|&a, &b| (q[a].0 + q[a].1).total_cmp(&(q[b].0 + q[b].1)))?;
    q.rotate_left(tl);
    Some(q)
}

/// En az 3 kenarın her birinin en az yarısı kenar haritasına (genişletilmiş) değmeli: metin bloğu,
/// "N" gibi iki kenarlı şekiller elenir; gölgede kalan tek kenarlı gerçek sayfa geçer.
fn edge_supported(q: &[(f32, f32); 4], edges: &GrayImage) -> bool {
    let (w, h) = edges.dimensions();
    let sides = (0..4)
        .filter(|&i| {
            let (a, b) = (q[i], q[(i + 1) % 4]);
            let n = (((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt() as u32).max(1);
            let hit = (0..=n)
                .filter(|&k| {
                    let t = k as f32 / n as f32;
                    // Köşeler görüntü içinde olduğundan taşma yok; yine de sınırla.
                    let x = ((a.0 + (b.0 - a.0) * t).round().max(0.0) as u32).min(w - 1);
                    let y = ((a.1 + (b.1 - a.1) * t).round().max(0.0) as u32).min(h - 1);
                    edges.get_pixel(x, y).0[0] > 0
                })
                .count() as u32;
            hit * 2 > n
        })
        .count();
    sides >= 3
}

/// Canny eşikleri görüntünün gürültüsüne göre: bitişik piksel farklarının ortancası düz bölgelerin
/// gürültüsünü verir. Taban 26/52, açık masada ~25 gri basamaklı sayfa kenarını da yakalar.
fn canny_thresholds(gray: &GrayImage) -> (f32, f32) {
    let mut hist = [0u32; 256];
    let mut n = 0u32;
    for row in gray.rows() {
        let mut prev: Option<u8> = None;
        for p in row.step_by(2) {
            if let Some(q) = prev {
                hist[usize::from(p.0[0].abs_diff(q))] += 1;
                n += 1;
            }
            prev = Some(p.0[0]);
        }
    }
    let (mut acc, mut med) = (0u32, 0usize);
    for (v, c) in hist.iter().enumerate() {
        acc += c;
        if acc * 2 >= n {
            med = v;
            break;
        }
    }
    let low = (8.0 * med as f32).max(26.0);
    (low, 2.0 * low)
}

/// `scale` = `Photo::scale()` (çalışma / tam boyut, eksen başına). Sonuç tam boyut pikselinde.
pub fn detect_quad(work: &RgbImage, scale: (f32, f32)) -> Option<Quad> {
    let (w, h) = work.dimensions();
    if w < MIN_SIDE || h < MIN_SIDE || !(scale.0 > 0.0 && scale.1 > 0.0) {
        return None;
    }
    let k = (DETECT_EDGE as f32 / w.max(h) as f32).min(1.0);
    let (sw, sh) = (((w as f32 * k).round() as u32).max(MIN_SIDE), ((h as f32 * k).round() as u32).max(MIN_SIDE));
    // Önce gri, sonra alan ortalamasıyla küçült (RGB yeniden örneklemeden ~3 kat hızlı).
    let gray = imageops::thumbnail(&imageops::grayscale(work), sw, sh);
    let (lo, hi) = canny_thresholds(&gray);
    let mut edges = canny(&gray, lo, hi);
    // Renk kanalı: mavi başlıklı kart gibi gri tonu zemine yakın ama rengi farklı kenarlar için.
    // Kroma = max(R,G,B) - min(R,G,B); parlaklıktan bağımsız, tek kanal olduğundan ucuz.
    let chroma = GrayImage::from_fn(w, h, |x, y| {
        let p = work.get_pixel(x, y).0;
        let c = p.iter().max().unwrap() - p.iter().min().unwrap();
        Luma([c])
    });
    let chroma = imageops::thumbnail(&chroma, sw, sh);
    let (clo, chi) = canny_thresholds(&chroma);
    for (e, c) in edges.pixels_mut().zip(canny(&chroma, clo, chi).pixels()) {
        e.0[0] = e.0[0].max(c.0[0]);
    }
    let support = dilate(&edges, Norm::LInf, 2);
    let img_area = f64::from(sw) * f64::from(sh);

    let mut best: Option<([(f32, f32); 4], f64)> = None;
    for c in find_contours::<i32>(&edges) {
        if c.border_type != BorderType::Outer || c.points.len() < 20 {
            continue;
        }
        let hull = convex_hull(c.points);
        let hull_area = contour_area(&hull);
        // Köşeler gövdenin uç noktalarından; Canny'nin köşe yuvarlaması birkaç pikseldir.
        let Some(q) = order(&hull.iter().map(|p| (p.x as f32, p.y as f32)).collect::<Vec<_>>()) else { continue };
        let a = area(&q);
        if a > 0.98 * img_area || a < 0.1 * img_area || a < 0.85 * hull_area {
            continue;
        }
        if !quad_valid(&Quad(q), sw, sh) || !edge_supported(&q, &support) {
            continue;
        }
        if best.is_none_or(|(_, ba)| a > ba) {
            best = Some((q, a));
        }
    }
    let (q, _) = best?;
    let (fx, fy) = (sw as f32 / w as f32, sh as f32 / h as f32);
    let full = q.map(|(x, y)| ((x + 0.5) / fx / scale.0, (y + 0.5) / fy / scale.1));
    Some(Quad(full))
}
