use super::detect::{full_quad, Quad};
use super::process::{adaptive_threshold, effective_quad, page_size_pt, page_size_pt_for, render_page, warp_size, Adjust, ColorMode, PageImage, ScanSize};
use image::{GrayImage, Luma, Rgb, RgbImage};
use imageproc::geometric_transformations::Projection;
use std::sync::mpsc;
use std::time::{Duration, Instant};

fn adj() -> Adjust {
    Adjust { rotation: 0, color: ColorMode::Color, brightness: 0, contrast: 0, shadow: false, size: ScanSize::Own }
}

fn rgb(p: PageImage) -> RgbImage {
    match p {
        PageImage::Rgb(i) => i,
        _ => panic!("RGB bekleniyordu"),
    }
}

fn near(a: f32, b: f32, tol: f32) -> bool {
    (a - b).abs() <= tol
}

#[test]
fn warp_size_averages_opposite_edges() {
    let q = Quad([(0.0, 0.0), (100.0, 0.0), (110.0, 50.0), (0.0, 50.0)]);
    // üst 100, alt 110; sol 50, sağ ~50,99
    let (w, h) = warp_size(&q);
    assert_eq!(w, 105);
    assert_eq!(h, 50);
}

/// Düzlemdeki 8×6 dama tahtasını (kare 60 px) verilen dörtgene çarpıtıp kaynak görüntü üretir.
fn warped_checker(sw: u32, sh: u32, q: &[(f32, f32); 4]) -> RgbImage {
    let plane = [(0.0, 0.0), (480.0, 0.0), (480.0, 360.0), (0.0, 360.0)];
    let to_plane = Projection::from_control_points(*q, plane).unwrap();
    let mut img = RgbImage::from_pixel(sw, sh, Rgb([128, 128, 128]));
    for y in 0..sh {
        for x in 0..sw {
            let (u, v) = to_plane * (x as f32 + 0.5, y as f32 + 0.5);
            if (0.0..480.0).contains(&u) && (0.0..360.0).contains(&v) {
                let on = ((u / 60.0) as u32 + (v / 60.0) as u32) % 2 == 0;
                let c = if on { 255 } else { 0 };
                img.put_pixel(x, y, Rgb([c, c, c]));
            }
        }
    }
    img
}

/// Bir doğru boyunca 128 geçişleri arasındaki koşu uzunlukları (baştaki ve sondaki yarım koşular atılır).
fn runs(values: impl Iterator<Item = u8>) -> Vec<usize> {
    let mut out = Vec::new();
    let (mut cur, mut len) = (None::<bool>, 0usize);
    for v in values {
        let hi = v >= 128;
        if cur == Some(hi) {
            len += 1;
        } else {
            if cur.is_some() {
                out.push(len);
            }
            cur = Some(hi);
            len = 1;
        }
    }
    out.push(len);
    out
}

#[test]
fn render_flattens_checkerboard() {
    let quad = [(80.0, 60.0), (540.0, 90.0), (520.0, 430.0), (60.0, 400.0)];
    let src = warped_checker(600, 500, &quad);
    let out = rgb(render_page(&src, (1.0, 1.0), &Quad(quad), &adj(), 4000));
    let (dw, dh) = out.dimensions();
    let (sq_w, sq_h) = (dw as f32 / 8.0, dh as f32 / 6.0);
    let row: Vec<u8> = (0..dw).map(|x| out.get_pixel(x, dh / 2 - 3).0[0]).collect();
    let col: Vec<u8> = (0..dh).map(|y| out.get_pixel(dw / 2 - 3, y).0[0]).collect();
    let (rr, cr) = (runs(row.into_iter()), runs(col.into_iter()));
    assert_eq!(rr.len(), 8, "{rr:?}");
    assert_eq!(cr.len(), 6, "{cr:?}");
    // Kare kenarı ±%3 (+ 1 px eşik payı); ilk/son koşu da tam karedir (kaynak sınırı dama sınırı).
    for r in &rr {
        assert!(near(*r as f32, sq_w, sq_w * 0.03 + 1.0), "yatay kare {r} / {sq_w}");
    }
    for r in &cr {
        assert!(near(*r as f32, sq_h, sq_h * 0.03 + 1.0), "dikey kare {r} / {sq_h}");
    }
}

#[test]
fn render_rotation_90_swaps_dimensions() {
    let src = RgbImage::from_pixel(200, 100, Rgb([10, 20, 30]));
    let q = full_quad(200, 100);
    let out = rgb(render_page(&src, (1.0, 1.0), &q, &Adjust { rotation: 90, ..adj() }, 4000));
    assert_eq!(out.dimensions(), (100, 200));
}

#[test]
fn rotation_applies_after_perspective() {
    // Dörtgenin sol üst köşesine kırmızı işaret; döndürmeden sonra işaretin yeri sağ üst / sağ alt / sol alt.
    let mut src = RgbImage::from_pixel(400, 300, Rgb([255, 255, 255]));
    for y in 40..70 {
        for x in 50..80 {
            src.put_pixel(x, y, Rgb([255, 0, 0]));
        }
    }
    let q = Quad([(40.0, 30.0), (360.0, 30.0), (360.0, 270.0), (40.0, 270.0)]);
    let red = |img: &RgbImage, x: u32, y: u32| {
        let p = img.get_pixel(x, y).0;
        p[0] > 200 && p[1] < 80
    };
    for (rot, corner) in [(0u16, 0usize), (90, 1), (180, 2), (270, 3)] {
        let out = rgb(render_page(&src, (1.0, 1.0), &q, &Adjust { rotation: rot, ..adj() }, 4000));
        let (w, h) = out.dimensions();
        let (x, y) = [(15, 15), (w - 15, 15), (w - 15, h - 15), (15, h - 15)][corner];
        assert!(red(&out, x, y), "rot {rot}: işaret köşe {corner}'de değil");
        let other = [(w - 15, h - 15), (15, h - 15), (15, 15), (w - 15, 15)][corner];
        assert!(!red(&out, other.0, other.1), "rot {rot}: karşı köşe de kırmızı");
    }
}

#[test]
fn render_skewed_crop_from_downscaled_source_matches_full_source() {
    let quad = Quad([(200.0, 100.0), (700.0, 150.0), (650.0, 500.0), (150.0, 450.0)]);
    let mut full = RgbImage::new(800, 600);
    for (x, y, p) in full.enumerate_pixels_mut() {
        let (fx, fy) = (x as f32, y as f32);
        let v = 128.0 + 100.0 * (fx / 60.0).sin() * (fy / 45.0).cos();
        *p = Rgb([v as u8, (fx / 800.0 * 255.0) as u8, (fy / 600.0 * 255.0) as u8]);
    }
    let small = image::imageops::resize(&full, 400, 240, image::imageops::FilterType::Triangle);
    let a = rgb(render_page(&full, (1.0, 1.0), &quad, &adj(), 500));
    let b = rgb(render_page(&small, (0.5, 0.4), &quad, &adj(), 500));
    assert_eq!(a.dimensions(), b.dimensions());
    let sum: u64 = a.as_raw().iter().zip(b.as_raw()).map(|(x, y)| u64::from(x.abs_diff(*y))).sum();
    let mean = sum as f64 / a.as_raw().len() as f64;
    assert!(mean < 6.0, "ortalama fark {mean}");
}

#[test]
fn bw_output_has_only_two_values() {
    let mut src = RgbImage::new(300, 200);
    for (x, y, p) in src.enumerate_pixels_mut() {
        let v = ((x * 7 + y * 3) % 256) as u8;
        *p = Rgb([v, v, v]);
    }
    let PageImage::Bw(g) = render_page(&src, (1.0, 1.0), &full_quad(300, 200), &Adjust { color: ColorMode::Bw, ..adj() }, 4000) else {
        panic!("Bw bekleniyordu")
    };
    assert!(g.pixels().all(|p| p.0[0] == 0 || p.0[0] == 255));
    assert!(g.pixels().any(|p| p.0[0] == 0) && g.pixels().any(|p| p.0[0] == 255));
}

#[test]
fn gray_output_is_single_channel() {
    let src = RgbImage::from_pixel(50, 40, Rgb([200, 100, 50]));
    let out = render_page(&src, (1.0, 1.0), &full_quad(50, 40), &Adjust { color: ColorMode::Gray, ..adj() }, 4000);
    assert!(matches!(out, PageImage::Gray(_)));
}

#[test]
fn bw_threshold_on_6000px_white_page_no_panic_single_value() {
    let g = GrayImage::from_pixel(6000, 6000, Luma([255]));
    let out = adaptive_threshold(&g, 0, 0);
    assert!(out.as_raw().iter().all(|&v| v == 255));
}

#[test]
fn bw_threshold_keeps_dark_text_on_uneven_page() {
    // Soldan sağa koyulaşan zemin üzerinde koyu çizgi: çizgi siyah, zemin beyaz kalmalı.
    let mut g = GrayImage::new(300, 200);
    for (x, _, p) in g.enumerate_pixels_mut() {
        *p = Luma([(250 - x / 4) as u8]);
    }
    for x in 100..200 {
        g.put_pixel(x, 100, Luma([30]));
    }
    let out = adaptive_threshold(&g, 0, 0);
    assert_eq!(out.get_pixel(150, 100).0[0], 0);
    assert_eq!(out.get_pixel(150, 50).0[0], 255);
    assert_eq!(out.get_pixel(20, 150).0[0], 255);
    assert_eq!(out.get_pixel(280, 150).0[0], 255);
}

fn mean_luma(img: &RgbImage, x0: u32, x1: u32) -> f64 {
    let (mut s, mut n) = (0u64, 0u64);
    for y in 0..img.height() {
        for x in x0..x1 {
            s += u64::from(img.get_pixel(x, y).0[0]);
            n += 1;
        }
    }
    s as f64 / n as f64
}

#[test]
fn shadow_removal_evens_half_shaded_page() {
    let mut src = RgbImage::from_pixel(400, 300, Rgb([255, 255, 255]));
    for y in 0..300 {
        for x in 0..200 {
            src.put_pixel(x, y, Rgb([153, 153, 153])); // %40 karartılmış
        }
    }
    let q = full_quad(400, 300);
    let diff = |shadow: bool| {
        let o = rgb(render_page(&src, (1.0, 1.0), &q, &Adjust { shadow, ..adj() }, 4000));
        (mean_luma(&o, 200, 400) - mean_luma(&o, 0, 200)).abs()
    };
    let (off, on) = (diff(false), diff(true));
    assert!(on < off / 3.0, "kapalı {off}, açık {on}");
}

#[test]
fn brightness_and_contrast_zero_is_identity_within_1() {
    let mut src = RgbImage::new(64, 48);
    for (x, y, p) in src.enumerate_pixels_mut() {
        *p = Rgb([(x * 4) as u8, (y * 5) as u8, ((x + y) * 2) as u8]);
    }
    let out = rgb(render_page(&src, (1.0, 1.0), &full_quad(64, 48), &adj(), 4000));
    assert_eq!(out.dimensions(), (64, 48));
    assert!(src.as_raw().iter().zip(out.as_raw()).all(|(a, b)| a.abs_diff(*b) <= 1));
    // Sıfırdan farklı değer gerçekten değiştirir.
    let br = rgb(render_page(&src, (1.0, 1.0), &full_quad(64, 48), &Adjust { brightness: 30, ..adj() }, 4000));
    assert!(br.get_pixel(10, 10).0[0] > out.get_pixel(10, 10).0[0] + 20);
}

#[test]
fn page_size_own_300dpi() {
    let ((w, h), img) = page_size_pt(2480, 3508, ScanSize::Own);
    assert!(near(w, 595.3, 0.5) && near(h, 842.0, 0.5), "{w}x{h}");
    assert_eq!(img, (0.0, 0.0, w, h));
}

#[test]
fn page_size_own_clamps_tiny_to_100mm() {
    // 200×120 px: 300 dpi'da ~17 mm; uzun kenar tam 100 mm, oran korunur.
    let ((w, h), _) = page_size_pt(200, 120, ScanSize::Own);
    assert!(near(w.max(h) * 25.4 / 72.0, 100.0, 0.01), "{w}x{h}");
    assert!(near(w / h, 200.0 / 120.0, 0.001));
}

#[test]
fn page_size_own_clamps_huge_to_1189mm() {
    let ((w, h), _) = page_size_pt(20000, 15000, ScanSize::Own);
    assert!(near(w.max(h) * 25.4 / 72.0, 1189.0, 0.01), "{w}x{h}");
    assert!(near(w / h, 20000.0 / 15000.0, 0.001));
}

#[test]
fn page_size_own_narrow_receipt_clamps_nothing_wrong() {
    // 600×4000 px = 2032 pt... 4000 px = 960 pt = 338.7 mm: aralıkta, sıkıştırma yok.
    let ((w, h), _) = page_size_pt(600, 4000, ScanSize::Own);
    assert!(near(w, 144.0, 0.01) && near(h, 960.0, 0.01), "{w}x{h}");
}

#[test]
fn page_size_a4_keeps_ratio_and_centres() {
    let ((pw, ph), (x, y, w, h)) = page_size_pt(600, 4000, ScanSize::A4);
    assert!(near(pw, 595.276, 0.01) && near(ph, 841.89, 0.01));
    assert!(near(h, ph, 0.01), "fiş boyuna sığmalı");
    assert!(near(w / h, 600.0 / 4000.0, 0.0005));
    assert!(near(x, (pw - w) / 2.0, 0.01) && near(y, 0.0, 0.01));
}

#[test]
fn page_size_a4_landscape_for_wide_image() {
    let ((pw, ph), (x, y, w, h)) = page_size_pt(3000, 2000, ScanSize::A4);
    assert!(pw > ph);
    assert!(near(w / h, 1.5, 0.001));
    assert!(near(x, (pw - w) / 2.0, 0.01) && near(y, (ph - h) / 2.0, 0.01));
    assert!(w <= pw + 0.01 && h <= ph + 0.01);
}

#[test]
fn own_page_size_ignores_max_edge_cap() {
    // Tam boyutta 8000×2000 px düzeltilmiş ölçü; görüntü 6000 px'e küçülür, sayfa küçülmez.
    let src = RgbImage::from_pixel(800, 200, Rgb([200, 200, 200]));
    let q = Quad([(0.0, 0.0), (8000.0, 0.0), (8000.0, 2000.0), (0.0, 2000.0)]);
    let a = adj();
    let out = rgb(render_page(&src, (0.1, 0.1), &q, &a, 6000));
    assert_eq!(out.dimensions(), (6000, 1500));
    let ((w, h), _) = page_size_pt_for(&q, &a, (800, 200));
    assert!(near(w, 8000.0 * 72.0 / 300.0, 0.01) && near(h, 2000.0 * 72.0 / 300.0, 0.01), "{w}x{h}");
    // Döndürmede sayfa da döner.
    let ((rw, rh), _) = page_size_pt_for(&q, &Adjust { rotation: 90, ..a }, (800, 200));
    assert!(near(rw, h, 0.01) && near(rh, w, 0.01));
}

#[test]
fn degenerate_zero_quad_does_not_hang() {
    let src = RgbImage::from_pixel(1, 1, Rgb([9, 9, 9]));
    let q = Quad([(0.0, 0.0); 4]);
    let a = Adjust { color: ColorMode::Bw, shadow: true, ..adj() };
    assert!(matches!(render_page(&src, (1.0, 1.0), &q, &a, 100), PageImage::Bw(_)));
}

#[test]
fn degenerate_nan_quad_does_not_panic() {
    let src = RgbImage::from_pixel(1, 1, Rgb([9, 9, 9]));
    let nan = Quad([(f32::NAN, 0.0); 4]);
    let _ = render_page(&src, (1.0, 1.0), &nan, &adj(), 100);
}

/// Takılırsa bütün paketi kilitlemek yerine 5 sn sonra başarısız olur.
fn watchdog<F: FnOnce() + Send + 'static>(f: F) {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        f();
        let _ = tx.send(());
    });
    rx.recv_timeout(Duration::from_secs(5)).expect("5 sn içinde bitmedi (takıldı ya da panik)");
}

fn tiny_src() -> RgbImage {
    RgbImage::from_pixel(40, 30, Rgb([90, 120, 150]))
}

#[test]
fn degenerate_scale_nan_inf_does_not_hang() {
    watchdog(|| {
        let q = full_quad(40, 30);
        for sc in [(f32::NAN, 1.0), (f32::INFINITY, 1.0), (1.0, f32::NEG_INFINITY), (0.0, 0.0), (-1.0, 2.0)] {
            let o = rgb(render_page(&tiny_src(), sc, &q, &adj(), 100));
            assert!(o.width() >= 1 && o.height() >= 1);
        }
    });
}

#[test]
fn degenerate_huge_quad_does_not_hang_or_overflow() {
    watchdog(|| {
        let big = Quad([(0.0, 0.0), (f32::MAX, 0.0), (f32::MAX, f32::MAX), (0.0, f32::MAX)]);
        let o = rgb(render_page(&tiny_src(), (2.0, 2.0), &big, &adj(), 100));
        assert!(o.width() <= 100 && o.height() <= 100);
        let e30 = Quad([(0.0, 0.0), (1e30, 0.0), (1e30, 1e30), (0.0, 1e30)]);
        let _ = render_page(&tiny_src(), (1.0, 1.0), &e30, &adj(), 100);
        // Dörtgen makul ama ölçek devasa: çarpım sonlu olmayabilir.
        let _ = render_page(&tiny_src(), (1e38, 1e38), &Quad([(0.0, 0.0), (40.0, 0.0), (40.0, 30.0), (0.0, 30.0)]), &adj(), 100);
        // Bow-tie: izdüşüm paydası hedefte sıfırı geçebilir.
        let bow = Quad([(0.0, 0.0), (40.0, 30.0), (40.0, 0.0), (0.0, 30.0)]);
        let _ = render_page(&tiny_src(), (1.0, 1.0), &bow, &adj(), 100);
    });
}

#[test]
fn invalid_quad_page_size_matches_render_fallback() {
    let src = RgbImage::from_pixel(400, 200, Rgb([5, 5, 5]));
    let q = Quad([(f32::NAN, 0.0); 4]);
    let a = adj();
    let o = rgb(render_page(&src, (1.0, 1.0), &q, &a, 6000));
    assert_eq!(o.dimensions(), (400, 200));
    let ((w, h), _) = page_size_pt_for(&q, &a, (400, 200));
    let ((ew, eh), _) = page_size_pt(400, 200, ScanSize::Own);
    assert!(near(w, ew, 0.01) && near(h, eh, 0.01), "{w}x{h}");
    assert_eq!(effective_quad(&q, (400, 200)), full_quad(400, 200));
}

/// Beyaz kâğıt üzerinde kâğıdın içinde bir renk bloğu (pencereden büyük).
fn paper_with_block(color: [u8; 3]) -> RgbImage {
    RgbImage::from_fn(800, 600, |x, y| if (240..560).contains(&x) && (180..420).contains(&y) { Rgb(color) } else { Rgb([255, 255, 255]) })
}

fn shadow_on() -> Adjust {
    Adjust { shadow: true, ..adj() }
}

#[test]
fn shadow_removal_keeps_coloured_card_ground() {
    let o = rgb(render_page(&paper_with_block([30, 80, 170]), (1.0, 1.0), &full_quad(800, 600), &shadow_on(), 800));
    let p = o.get_pixel(400, 300).0;
    // Renk yönü korunur (en çok 2× kazanç): mavi baskın, kırmızı belirgin koyu.
    assert!(p[2] > p[1] + 60 && p[1] > p[0] + 60, "{p:?}");
    assert!(p[0] < 100, "{p:?}");
}

#[test]
fn shadow_removal_keeps_red_block_red() {
    let o = rgb(render_page(&paper_with_block([180, 60, 40]), (1.0, 1.0), &full_quad(800, 600), &shadow_on(), 800));
    let p = o.get_pixel(400, 300).0;
    assert!(p[0] > p[1] + 80 && p[0] > p[2] + 100, "{p:?}");
}

#[test]
fn shadow_removal_does_not_lift_dark_surround() {
    let mut rng = 12345u64;
    let mut src = RgbImage::new(800, 600);
    for (x, y, p) in src.enumerate_pixels_mut() {
        rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let n = ((rng >> 33) % 9) as i32 - 4;
        let inside = (120..680).contains(&x) && (90..510).contains(&y);
        let v = if inside { 240 } else { (45 + n) as u8 };
        *p = Rgb([v, v, v]);
    }
    let o = rgb(render_page(&src, (1.0, 1.0), &full_quad(800, 600), &shadow_on(), 800));
    let m = mean_luma(&o, 0, 100);
    assert!(m < 130.0, "koyu zemin {m}'e açıldı");
    assert!(o.get_pixel(400, 300).0[0] > 230);
}

#[test]
fn shadow_removal_keeps_text_ink_dark() {
    let mut src = RgbImage::from_pixel(800, 600, Rgb([220, 220, 220]));
    for y in (50..550).step_by(25) {
        for x in 60..740 {
            for dy in 0..3 {
                src.put_pixel(x, y + dy, Rgb([40, 40, 40]));
            }
        }
    }
    let o = rgb(render_page(&src, (1.0, 1.0), &full_quad(800, 600), &shadow_on(), 800));
    assert!(o.get_pixel(400, 51).0[0] < 80);
    assert!(o.get_pixel(400, 62).0[0] > 240);
}

fn black_count(g: &GrayImage) -> usize {
    g.pixels().filter(|p| p.0[0] == 0).count()
}

fn bw(src: &RgbImage, brightness: i8, contrast: i8) -> GrayImage {
    match render_page(src, (1.0, 1.0), &full_quad(src.width(), src.height()), &Adjust { color: ColorMode::Bw, brightness, contrast, ..adj() }, 4000) {
        PageImage::Bw(g) => g,
        _ => panic!("Bw bekleniyordu"),
    }
}

fn gray_rgb(g: &GrayImage) -> RgbImage {
    RgbImage::from_fn(g.width(), g.height(), |x, y| Rgb([g.get_pixel(x, y).0[0]; 3]))
}

/// Kâğıt 200; 10 sütun, her biri 4 px'lik çizgi, mürekkep kâğıttan 4,8,…,40 koyu.
fn faint_ink_page() -> GrayImage {
    let mut g = GrayImage::from_pixel(400, 200, Luma([200]));
    for i in 0..10u32 {
        for y in 20..180 {
            for x in 0..4 {
                g.put_pixel(20 + i * 38 + x, y, Luma([200 - 4 * (i as u8 + 1)]));
            }
        }
    }
    g
}

#[test]
fn bw_brightness_biases_threshold_and_contrast_tightens_it() {
    let src = gray_rgb(&faint_ink_page());
    let base = black_count(&bw(&src, 0, 0));
    assert!(base > 0);
    // Parlak: daha az siyah; koyu: daha çok.
    assert!(black_count(&bw(&src, 50, 0)) < base);
    assert!(black_count(&bw(&src, -50, 0)) > base);
    // Kontrast yüksek: ofset büyür, daha sıkı kesim.
    assert!(black_count(&bw(&src, 0, 50)) < base);
    assert!(black_count(&bw(&src, 0, -50)) > base);
}

#[test]
fn bw_shadowed_noisy_paper_is_not_speckled() {
    let mut rng = 99u64;
    let g = GrayImage::from_fn(600, 450, |_, _| {
        rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        // yaklaşık σ ≈ 6: üç düzgün sayının toplamı
        let n = ((rng >> 33) % 21) as i32 + ((rng >> 40) % 21) as i32 + ((rng >> 47) % 21) as i32 - 30;
        Luma([(110 + n / 2).clamp(0, 255) as u8])
    });
    let out = adaptive_threshold(&g, 0, 0);
    let frac = black_count(&out) as f64 / (600.0 * 450.0);
    assert!(frac < 0.005, "siyah oranı {frac}");
}

#[test]
fn bw_solid_dark_block_stays_solid() {
    let mut g = GrayImage::from_pixel(600, 450, Luma([215]));
    for y in 100..350 {
        for x in 150..450 {
            g.put_pixel(x, y, Luma([40]));
        }
    }
    let out = adaptive_threshold(&g, 0, 0);
    let inside = (120..330).flat_map(|y| (170..430).map(move |x| (x, y))).filter(|&(x, y)| out.get_pixel(x, y).0[0] == 0).count();
    assert!(inside as f64 >= 0.95 * (210.0 * 260.0), "dolu blok {inside}");
}

#[test]
fn bw_one_pixel_faint_line_survives_ink_185_on_215() {
    let mut g = GrayImage::from_pixel(600, 450, Luma([215]));
    for x in 100..500 {
        g.put_pixel(x, 200, Luma([185]));
    }
    let out = adaptive_threshold(&g, 0, 0);
    assert!((150..450).all(|x| out.get_pixel(x, 200).0[0] == 0), "çizgi kayboldu");
    assert_eq!(out.get_pixel(300, 190).0[0], 255);
}

/// Aynı kural, her piksel için pencereyi baştan toplayan saf uygulama.
fn naive_threshold(g: &GrayImage, brightness: i8, contrast: i8) -> GrayImage {
    let (w, h) = g.dimensions();
    let r = (w.max(h) as i64 / 16).max(7);
    let ratio = (900 - i64::from(brightness) * 2) as u64;
    let off = (6 + i64::from(contrast) * 6 / 50) as u64;
    GrayImage::from_fn(w, h, |x, y| {
        let (mut sum, mut cnt) = (0u64, 0u64);
        for yy in (i64::from(y) - r).max(0)..=(i64::from(y) + r).min(i64::from(h) - 1) {
            for xx in (i64::from(x) - r).max(0)..=(i64::from(x) + r).min(i64::from(w) - 1) {
                sum += u64::from(g.get_pixel(xx as u32, yy as u32).0[0]);
                cnt += 1;
            }
        }
        let v = u64::from(g.get_pixel(x, y).0[0]);
        Luma([if v < 60 || (v + off) * 1000 * cnt < sum * ratio { 0 } else { 255 }])
    })
}

#[test]
fn threshold_matches_naive_implementation_on_random_images() {
    let mut rng = 7u64;
    for (i, &(w, h)) in [(1u32, 1u32), (1, 40), (40, 1), (5, 200), (200, 5), (7, 7), (33, 47), (130, 90)].iter().enumerate() {
        let g = GrayImage::from_fn(w, h, |_, _| {
            rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            Luma([(rng >> 33) as u8])
        });
        let (b, c) = [(0i8, 0i8), (30, -20), (-50, 50)][i % 3];
        assert_eq!(adaptive_threshold(&g, b, c).as_raw(), naive_threshold(&g, b, c).as_raw(), "{w}x{h} b{b} c{c}");
    }
}

#[test]
fn contrast_maps_values_with_sign_and_magnitude() {
    let src = |v: u8| RgbImage::from_pixel(8, 8, Rgb([v, v, v]));
    let px = |v: u8, b: i8, c: i8| rgb(render_page(&src(v), (1.0, 1.0), &full_quad(8, 8), &Adjust { brightness: b, contrast: c, ..adj() }, 100)).get_pixel(3, 3).0[0];
    assert!(px(200, 0, 50).abs_diff(236) <= 1);
    assert!(px(56, 0, 50).abs_diff(20) <= 1);
    assert!(px(200, 0, -50).abs_diff(164) <= 1);
    assert!(px(100, -50, 0) < 100 - 50);
    assert!(px(100, 50, 0) > 100 + 50);
    // Aşırı değerler panik yapmaz, sınırlanır.
    assert_eq!(px(200, i8::MIN, i8::MIN), px(200, -50, -50));
    assert_eq!(px(200, i8::MAX, i8::MAX), px(200, 50, 50));
}

#[test]
fn gray_value_is_luma() {
    let src = RgbImage::from_pixel(8, 8, Rgb([200, 100, 50]));
    let PageImage::Gray(g) = render_page(&src, (1.0, 1.0), &full_quad(8, 8), &Adjust { color: ColorMode::Gray, ..adj() }, 100) else { panic!() };
    assert!(g.get_pixel(3, 3).0[0].abs_diff(118) <= 1);
}

#[test]
fn page_size_a4_square_image_is_portrait_centred() {
    let ((pw, ph), (x, y, w, h)) = page_size_pt(1000, 1000, ScanSize::A4);
    assert!(ph > pw);
    assert!(near(w, pw, 0.01) && near(h, pw, 0.01));
    assert!(near(x, 0.0, 0.01) && near(y, (ph - w) / 2.0, 0.01));
    let ((w0, h0), _) = page_size_pt(0, 0, ScanSize::Own);
    assert!(w0.is_finite() && h0.is_finite() && w0 > 0.0);
}

#[test]
#[ignore = "yalnız ölçüm: cargo test ... -- --ignored --nocapture"]
fn render_timing_report() {
    let work = RgbImage::from_fn(2000, 1468, |x, y| Rgb([(x % 251) as u8, (y % 241) as u8, 200]));
    let q = full_quad(2000, 1468);
    for (name, color) in [("renkli", ColorMode::Color), ("siyah-beyaz", ColorMode::Bw)] {
        let a = Adjust { color, shadow: true, brightness: 10, contrast: 10, ..adj() };
        let t = Instant::now();
        let _ = render_page(&work, (1.0, 1.0), &q, &a, 2000);
        println!("2000x1468 {name} (gölge+B/K açık), debug: {:?}", t.elapsed());
    }
}

#[test]
fn shadow_removal_hard_edge_leaves_no_dark_band() {
    // Sert gölge kenarı (sol 140, sağ 235): kenarın koyu tarafı da beyaza açılmalı (kapama, yalnız en büyük değil).
    let src = RgbImage::from_fn(800, 600, |x, _| if x < 400 { Rgb([140; 3]) } else { Rgb([235; 3]) });
    let o = rgb(render_page(&src, (1.0, 1.0), &full_quad(800, 600), &shadow_on(), 800));
    assert!(o.get_pixel(370, 300).0[0] > 235, "koyu bant {}", o.get_pixel(370, 300).0[0]);
}
