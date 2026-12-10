use mupdf::{Colorspace, Image, Pixmap};

const WIDTH: i32 = 8000;
const HEIGHT: i32 = 6000;

#[test]
fn baseline_jpeg_validation_uses_scaled_scanlines() {
    let bytes = include_bytes!("../../../tests/fixtures/jpeg-baseline-8000x6000.jpg");
    assert!(bytes.windows(2).any(|marker| marker == [0xff, 0xc0]));
    let image = Image::from_bytes(bytes).unwrap();
    assert_eq!((image.width(), image.height()), (WIDTH as u32, HEIGHT as u32));

    let largest = Image::jpeg_validation_largest_allocation(bytes).unwrap();
    // Ölçek kaldırılırsa tek bir RGB satırı bile 24.000 bayt ister.
    assert!((1..20_000).contains(&largest), "largest allocation: {largest} bytes");
}

#[test]
fn progressive_jpeg_validation_uses_no_full_size_pixmap() {
    let mut pixmap = Pixmap::new_with_w_h(&Colorspace::device_rgb(), WIDTH, HEIGHT, false).unwrap();
    pixmap.samples_mut().fill(128);
    let mut bytes = Vec::new();
    pixmap.write_jpeg(&mut bytes, 85).unwrap();
    assert!(bytes.windows(2).any(|marker| marker == [0xff, 0xc2]));
    drop(pixmap);

    let largest = Image::jpeg_validation_largest_allocation(&bytes).unwrap();
    // Aşamalı JPEG'de katsayılar tutulur, tam boyutlu RGB piksel tamponu gerekmez.
    let pixmap_bytes = (WIDTH * HEIGHT * 3) as usize;
    assert!((1..pixmap_bytes).contains(&largest), "largest allocation: {largest} bytes");
}
