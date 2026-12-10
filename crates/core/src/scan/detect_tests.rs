use super::detect::{detect_quad, full_quad, quad_valid, Quad};
use image::{Rgb, RgbImage};
use std::time::Instant;

struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) as u32
    }
    /// -amp..=amp
    fn noise(&mut self, amp: i32) -> i32 {
        (self.next() % (2 * amp as u32 + 1)) as i32 - amp
    }
}

fn inside(q: &[(f32, f32); 4], x: f32, y: f32) -> bool {
    let mut sign = 0.0f32;
    for i in 0..4 {
        let (a, b) = (q[i], q[(i + 1) % 4]);
        let cr = (b.0 - a.0) * (y - a.1) - (b.1 - a.1) * (x - a.0);
        if cr == 0.0 {
            continue;
        }
        if sign != 0.0 && cr.signum() != sign {
            return false;
        }
        sign = cr.signum();
    }
    true
}

/// Dokulu zemin (`bg`), verilen dörtgene beyaz kâğıt, içinde koyu metin çizgileri, hafif gürültü.
fn synth(w: u32, h: u32, page: [(f32, f32); 4], bg: u8, seed: u64) -> RgbImage {
    let mut rng = Lcg(seed);
    let mut img = RgbImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let tex = (((x / 40 + y / 40) % 2) * 10) as i32; // zemin dokusu
            let mut v = i32::from(bg) + tex;
            if inside(&page, x as f32 + 0.5, y as f32 + 0.5) {
                v = 245;
                // Metin çizgileri: sayfanın kenar vektörlerine izdüşümle (döndürülmüş sayfada da çalışır).
                let (eu, ev) = ((page[1].0 - page[0].0, page[1].1 - page[0].1), (page[3].0 - page[0].0, page[3].1 - page[0].1));
                let (rx, ry) = (x as f32 - page[0].0, y as f32 - page[0].1);
                let u = (rx * eu.0 + ry * eu.1) / (eu.0 * eu.0 + eu.1 * eu.1).max(1.0);
                let t = (rx * ev.0 + ry * ev.1) / (ev.0 * ev.0 + ev.1 * ev.1).max(1.0);
                let text = (0.08..0.92).contains(&t) && (0.1..0.9).contains(&u) && (t * 40.0).fract() < 0.35;
                if text {
                    v = 70;
                }
            }
            let v = (v + rng.noise(4)).clamp(0, 255) as u8;
            img.put_pixel(x, y, Rgb([v, v, v]));
        }
    }
    img
}

/// Beklenen köşeler: saat yönünde, ilk köşe toplamı en küçük olan (dedektörün etiketi).
fn normalized(b: &[(f32, f32); 4]) -> [(f32, f32); 4] {
    let mut b = *b;
    let tl = (0..4).min_by(|&i, &j| (b[i].0 + b[i].1).total_cmp(&(b[j].0 + b[j].1))).unwrap();
    b.rotate_left(tl);
    b
}

fn max_err(a: &Quad, b: &[(f32, f32); 4]) -> f32 {
    max_err_exact(a, &normalized(b))
}

fn max_err_exact(a: &Quad, b: &[(f32, f32); 4]) -> f32 {
    a.0.iter().zip(b).map(|(p, q)| ((p.0 - q.0).powi(2) + (p.1 - q.1).powi(2)).sqrt()).fold(0.0, f32::max)
}

#[test]
fn detect_finds_skewed_page_within_6px() {
    let cases: [[(f32, f32); 4]; 4] = [
        [(120.0, 90.0), (880.0, 70.0), (910.0, 690.0), (100.0, 670.0)],
        [(200.0, 60.0), (900.0, 150.0), (830.0, 700.0), (90.0, 600.0)],
        [(60.0, 120.0), (800.0, 40.0), (950.0, 650.0), (150.0, 720.0)],
        [(150.0, 100.0), (850.0, 110.0), (800.0, 700.0), (200.0, 690.0)],
    ];
    for (i, page) in cases.iter().enumerate() {
        let img = synth(1000, 760, *page, 40, 7 + i as u64);
        let q = detect_quad(&img, (1.0, 1.0)).unwrap_or_else(|| panic!("case {i}: no quad"));
        let e = max_err(&q, page);
        assert!(e <= 6.0, "case {i}: corner error {e}px, quad {q:?}");
    }
}

#[test]
fn detect_low_contrast_background() {
    // Açık gri zemin (190) üzerinde beyaz kâğıt: bulunmalı.
    let page = [(150.0, 100.0), (850.0, 90.0), (880.0, 680.0), (120.0, 690.0)];
    let img = synth(1000, 760, page, 190, 21);
    let q = detect_quad(&img, (1.0, 1.0)).expect("quad");
    let e = max_err(&q, &page);
    assert!(e <= 6.0, "corner error {e}px, quad {q:?}");
}

#[test]
fn detect_light_table_page_245_on_210() {
    let page = [(150.0, 100.0), (850.0, 90.0), (880.0, 680.0), (120.0, 690.0)];
    let img = synth(1000, 760, page, 210, 23);
    let q = detect_quad(&img, (1.0, 1.0)).expect("quad");
    let e = max_err(&q, &page);
    assert!(e <= 6.0, "corner error {e}px, quad {q:?}");
}

/// Dikdörtgen (üst kenar `top_shrink` kadar kısa), merkez ve açı verilir; TL, TR, BR, BL.
fn rotated_page(c: (f32, f32), w: f32, h: f32, top_shrink: f32, deg: f32) -> [(f32, f32); 4] {
    let (s, co) = deg.to_radians().sin_cos();
    let tw = w * (1.0 - top_shrink);
    [(-tw / 2.0, -h / 2.0), (tw / 2.0, -h / 2.0), (w / 2.0, h / 2.0), (-w / 2.0, h / 2.0)]
        .map(|(x, y)| (c.0 + x * co - y * s, c.1 + x * s + y * co))
}

/// Döngüsel kaymaya duyarsız hata: tam 45 derecede iki köşenin x+y değeri eşit olur, etiket belirsizdir.
fn max_err_any_label(a: &Quad, b: &[(f32, f32); 4]) -> f32 {
    (0..4)
        .map(|r| {
            let mut c = *b;
            c.rotate_left(r);
            max_err_exact(a, &c)
        })
        .fold(f32::MAX, f32::min)
}

#[test]
fn detect_finds_rotated_and_perspective_pages_within_6px() {
    // 1000x760 görüntü: düz dikdörtgen 30/45/60/90 derece, perspektifli (üst kenar %30 kısa) -35/35/45/55.
    let mut cases: Vec<(f32, f32)> = [30.0, 45.0, 60.0, 90.0].iter().map(|&d| (0.0, d)).collect();
    cases.extend([-35.0, 35.0, 45.0, 55.0].iter().map(|&d| (0.3, d)));
    for (i, (shrink, deg)) in cases.into_iter().enumerate() {
        let page = rotated_page((500.0, 380.0), 520.0, 380.0, shrink, deg);
        let img = synth(1000, 760, page, 40, 100 + i as u64);
        let q = detect_quad(&img, (1.0, 1.0)).unwrap_or_else(|| panic!("shrink {shrink} deg {deg}: no quad"));
        let e = max_err_any_label(&q, &page);
        assert!(e <= 6.0, "shrink {shrink} deg {deg}: corner error {e}px, quad {q:?}");
    }
}

#[test]
fn detect_finds_rotated_page_in_2000px_image() {
    // 2000x1500 görüntü, 45 derece döndürülmüş sayfa (algılama 600 px'te yapılır, hata 3,3 kat büyür).
    let page = rotated_page((1000.0, 750.0), 1100.0, 800.0, 0.0, 45.0);
    let img = synth(2000, 1500, page, 40, 77);
    let q = detect_quad(&img, (1.0, 1.0)).expect("quad");
    let e = max_err_any_label(&q, &page);
    assert!(e <= 6.0, "corner error {e}px, quad {q:?}");
}

#[test]
fn detect_labels_tilted_page_clockwise_from_top_left() {
    // 30 derece: etiket belirsiz değil, ilk köşe toplamı en küçük olan, sıra saat yönünde.
    let page = rotated_page((500.0, 380.0), 520.0, 380.0, 0.0, 30.0);
    let q = detect_quad(&synth(1000, 760, page, 40, 91), (1.0, 1.0)).expect("quad");
    assert!(max_err(&q, &page) <= 6.0, "{q:?}");
}

#[test]
fn detect_page_partly_out_of_frame_stays_inside_photo() {
    // Sayfanın üstü kadrajın dışında: kırpılmış dörtgen geçerli ve alt köşeler doğru olmalı.
    let page = [(150.0, -150.0), (850.0, -100.0), (880.0, 680.0), (120.0, 690.0)];
    let img = synth(1000, 760, page, 40, 31);
    let q = detect_quad(&img, (1.0, 1.0)).expect("quad");
    assert!(quad_valid(&q, 1000, 760), "{q:?}");
    let (br, bl) = (q.0[2], q.0[3]);
    assert!(((br.0 - 880.0).powi(2) + (br.1 - 680.0).powi(2)).sqrt() <= 6.0, "{q:?}");
    assert!(((bl.0 - 120.0).powi(2) + (bl.1 - 690.0).powi(2)).sqrt() <= 6.0, "{q:?}");
    assert!(q.0[0].1 < 8.0 && q.0[1].1 < 8.0, "{q:?}");
}

/// Belgesiz görüntüler: kalın çizgiler ve dikdörtgenler çizen yardımcı.
fn plain_bg(w: u32, h: u32, v: u8, seed: u64) -> RgbImage {
    let mut rng = Lcg(seed);
    let mut img = RgbImage::new(w, h);
    for p in img.pixels_mut() {
        let g = (i32::from(v) + rng.noise(4)).clamp(0, 255) as u8;
        *p = Rgb([g, g, g]);
    }
    img
}

fn stroke(img: &mut RgbImage, a: (f32, f32), b: (f32, f32), half: f32, v: u8) {
    let (w, h) = img.dimensions();
    let n = ((b.0 - a.0).abs().max((b.1 - a.1).abs()) as u32).max(1) * 2;
    for k in 0..=n {
        let t = k as f32 / n as f32;
        let (cx, cy) = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
        for y in (cy - half).floor().max(0.0) as u32..=((cy + half).ceil().max(0.0) as u32).min(h - 1) {
            for x in (cx - half).floor().max(0.0) as u32..=((cx + half).ceil().max(0.0) as u32).min(w - 1) {
                img.put_pixel(x, y, Rgb([v, v, v]));
            }
        }
    }
}

#[test]
fn detect_returns_none_for_very_noisy_photo_without_document() {
    // Güçlü gürültü (±30) sabit eşikle kenar yağmuru üretir; eşik gürültüye göre uyarlanmalı.
    let mut rng = Lcg(61);
    let mut img = RgbImage::new(900, 700);
    for p in img.pixels_mut() {
        let g = (128 + rng.noise(30)).clamp(0, 255) as u8;
        *p = Rgb([g, g, g]);
    }
    assert!(detect_quad(&img, (1.0, 1.0)).is_none());
}

#[test]
fn detect_rejects_two_sided_figure() {
    // Belgesiz, düz zeminde kalın "N" harfi: iki yan kenar tam desteklenir, üst ve alt desteksiz.
    let mut img = plain_bg(1000, 760, 200, 41);
    stroke(&mut img, (300.0, 60.0), (300.0, 698.0), 3.0, 30);
    stroke(&mut img, (705.0, 60.0), (705.0, 698.0), 3.0, 30);
    stroke(&mut img, (300.0, 60.0), (705.0, 698.0), 3.0, 30);
    assert!(detect_quad(&img, (1.0, 1.0)).is_none());
}

#[test]
fn detect_returns_none_for_cluttered_photo_without_document() {
    let mut rng = Lcg(55);
    let mut img = plain_bg(1000, 760, 150, 43);
    for _ in 0..10 {
        let a = ((rng.next() % 1000) as f32, (rng.next() % 760) as f32);
        let b = ((rng.next() % 1000) as f32, (rng.next() % 760) as f32);
        stroke(&mut img, a, b, 2.5, (rng.next() % 60) as u8);
    }
    for _ in 0..6 {
        let (x, y) = ((rng.next() % 800) as f32, (rng.next() % 600) as f32);
        let (w, h) = (30.0 + (rng.next() % 120) as f32, 20.0 + (rng.next() % 80) as f32);
        for yy in y as u32..(y + h) as u32 {
            for xx in x as u32..(x + w) as u32 {
                img.put_pixel(xx, yy, Rgb([230, 230, 230]));
            }
        }
    }
    assert!(detect_quad(&img, (1.0, 1.0)).is_none());
}

#[test]
fn detect_returns_none_for_photo_without_document() {
    let mut rng = Lcg(3);
    let (w, h) = (900u32, 700u32);
    let mut img = RgbImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let g = (60 + (x + y) / 12) as i32 + rng.noise(10); // degrade + gürültü
            let g = g.clamp(0, 255) as u8;
            img.put_pixel(x, y, Rgb([g, g, g]));
        }
    }
    assert!(detect_quad(&img, (1.0, 1.0)).is_none());
}

#[test]
fn detect_returns_none_when_page_fills_photo() {
    // Kenarlardan 3 px içeride: alan %98,6, bulunsa bile reddedilmeli.
    let page = [(3.0, 3.0), (997.0, 3.0), (997.0, 757.0), (3.0, 757.0)];
    let img = synth(1000, 760, page, 40, 5);
    assert!(detect_quad(&img, (1.0, 1.0)).is_none());
}

#[test]
fn detect_returns_none_for_tiny_page() {
    // Sayfa fotoğrafın ~%6,6'sı: %10'un altı reddedilir.
    let page = [(400.0, 250.0), (650.0, 250.0), (650.0, 450.0), (400.0, 450.0)];
    assert!(detect_quad(&synth(1000, 760, page, 40, 17), (1.0, 1.0)).is_none());
}

/// Kimlik kartı benzeri: üst %28 mavi, alt açık, kahverengi gürültülü zeminde, hafif döndürülmüş (~%12,6).
fn card_scene() -> (RgbImage, [(f32, f32); 4]) {
    let blue = [38, 88, 157];
    let page = rotated_page((500.0, 380.0), 330.0, 290.0, 0.0, 4.0);
    let mut rng = Lcg(88);
    let mut img = RgbImage::new(1000, 760);
    let ev = (page[3].0 - page[0].0, page[3].1 - page[0].1);
    for y in 0..760 {
        for x in 0..1000 {
            let mut c = [84, 66, 46];
            if inside(&page, x as f32 + 0.5, y as f32 + 0.5) {
                let (rx, ry) = (x as f32 - page[0].0, y as f32 - page[0].1);
                let t = (rx * ev.0 + ry * ev.1) / (ev.0 * ev.0 + ev.1 * ev.1);
                c = if t < 0.28 { blue } else { [230, 234, 243] };
            }
            img.put_pixel(x, y, Rgb(c.map(|v| (i32::from(v) + rng.noise(4)).clamp(0, 255) as u8)));
        }
    }
    (img, page)
}

#[test]
fn detect_finds_card_with_blue_header_on_brown_table() {
    let (img, page) = card_scene();
    let q = detect_quad(&img, (1.0, 1.0)).expect("quad");
    let e = max_err(&q, &page);
    assert!(e <= 6.0, "corner error {e}px, quad {q:?}");
}

#[test]
fn detect_ignores_saturated_block_on_full_frame_page() {
    // Açık sayfa kadrajı dolduruyor; içindeki ~%7'lik doymuş kırmızı blok %10 tabanının altında kalır.
    let mut img = plain_bg(1000, 760, 240, 61);
    for y in 300..530 {
        for x in 400..630 {
            img.put_pixel(x, y, Rgb([220, 30, 30]));
        }
    }
    let q = detect_quad(&img, (1.0, 1.0));
    assert!(q.is_none(), "{q:?}");
}

#[test]
fn detect_white_page_on_white_table_does_not_return_garbage() {
    // Bu test yalnız çöp sonucu (geçersiz ya da yanlış dörtgen) engeller: sayfa görünmezken `None` kabul edilir.
    let page = [(150.0, 100.0), (850.0, 90.0), (880.0, 680.0), (120.0, 690.0)];
    let img = synth(1000, 760, page, 232, 11);
    if let Some(q) = detect_quad(&img, (1.0, 1.0)) {
        assert!(quad_valid(&q, 1000, 760), "invalid quad {q:?}");
        let e = max_err(&q, &page);
        assert!(e <= 10.0, "corner error {e}px, quad {q:?}");
    }
}

#[test]
fn quad_valid_rejects_self_intersecting_and_outside() {
    let ok = Quad([(10.0, 10.0), (90.0, 10.0), (90.0, 90.0), (10.0, 90.0)]);
    assert!(quad_valid(&ok, 100, 100));
    assert!(quad_valid(&full_quad(100, 100), 100, 100));
    let bowtie = Quad([(10.0, 10.0), (90.0, 90.0), (90.0, 10.0), (10.0, 90.0)]);
    assert!(!quad_valid(&bowtie, 100, 100));
    let outside = Quad([(-5.0, 10.0), (90.0, 10.0), (90.0, 90.0), (10.0, 90.0)]);
    assert!(!quad_valid(&outside, 100, 100));
    let ccw = Quad([(10.0, 10.0), (10.0, 90.0), (90.0, 90.0), (90.0, 10.0)]);
    assert!(!quad_valid(&ccw, 100, 100));
    let tiny = Quad([(10.0, 10.0), (20.0, 10.0), (20.0, 20.0), (10.0, 20.0)]);
    assert!(!quad_valid(&tiny, 100, 100));
    let nan = Quad([(f32::NAN, 10.0), (90.0, 10.0), (90.0, 90.0), (10.0, 90.0)]);
    assert!(!quad_valid(&nan, 100, 100));
    let collinear = Quad([(10.0, 10.0), (50.0, 10.0), (90.0, 10.0), (10.0, 90.0)]);
    assert!(!quad_valid(&collinear, 100, 100));
}

#[test]
fn detect_runs_under_300ms_for_2000px_work_copy() {
    let page = [(300.0, 200.0), (1700.0, 180.0), (1760.0, 1350.0), (240.0, 1380.0)];
    let img = synth(2000, 1500, page, 40, 9);
    let t = Instant::now();
    let q = detect_quad(&img, (1.0, 1.0));
    let ms = t.elapsed().as_millis();
    let q = q.expect("quad");
    println!("detect 2000px: {ms} ms, corner error {} px", max_err(&q, &page));
    assert!(max_err(&q, &page) <= 8.0, "{q:?}");
    #[cfg(not(debug_assertions))]
    assert!(ms < 300, "{ms} ms");
}

#[test]
fn detect_scales_per_axis_back_to_full_size() {
    // Çalışma kopyası 1000x760; tam boyut 4000x1520 (x 4 kat, y 2 kat).
    let page = [(150.0, 100.0), (850.0, 90.0), (880.0, 680.0), (120.0, 690.0)];
    let img = synth(1000, 760, page, 40, 13);
    let q = detect_quad(&img, (0.25, 0.5)).expect("quad");
    let expected = page.map(|(x, y)| (x * 4.0, y * 2.0));
    let e = max_err(&q, &expected);
    assert!(e <= 24.0, "corner error {e}px (full size), quad {q:?}");
}

#[test]
fn detect_never_panics_on_degenerate_images() {
    for (w, h) in [(1, 1), (1, 500), (500, 1), (23, 23), (24, 24), (30, 2000)] {
        let _ = detect_quad(&RgbImage::new(w, h), (1.0, 1.0));
        let _ = detect_quad(&RgbImage::from_pixel(w, h, Rgb([255, 255, 255])), (1.0, 1.0));
    }
    let mut rng = Lcg(1);
    let mut noise = RgbImage::new(300, 200);
    for p in noise.pixels_mut() {
        *p = Rgb([rng.next() as u8, rng.next() as u8, rng.next() as u8]);
    }
    let _ = detect_quad(&noise, (1.0, 1.0));
    assert!(detect_quad(&noise, (0.0, 1.0)).is_none());
    assert!(full_quad(0, 0).0.iter().all(|p| *p == (0.0, 0.0)));
}

#[test]
fn quad_valid_matches_shared_vectors() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/scan/quad_vectors.json");
    let json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let cases = json["cases"].as_array().unwrap();
    assert!(cases.len() >= 12);
    for c in cases {
        let p = |i: usize, j: usize| c["quad"][i][j].as_f64().unwrap() as f32;
        let q = Quad([(p(0, 0), p(0, 1)), (p(1, 0), p(1, 1)), (p(2, 0), p(2, 1)), (p(3, 0), p(3, 1))]);
        let (w, h) = (c["w"].as_u64().unwrap() as u32, c["h"].as_u64().unwrap() as u32);
        assert_eq!(quad_valid(&q, w, h), c["valid"].as_bool().unwrap(), "{}", c["name"]);
    }
}
