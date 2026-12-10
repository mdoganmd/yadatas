use std::io::Write;

use mupdf::pdf::{ImageRewriteOptions, PdfDocument, PdfObject, PdfWriteOptions};
use mupdf::{Colorspace, Error, Image, Matrix, Pixmap};

const BALANCED: ImageRewriteOptions = ImageRewriteOptions {
    above_dpi: 190,
    target_dpi: 150,
    jpeg_quality: 80,
};

fn pdf(objects: &[Vec<u8>]) -> Vec<u8> {
    let mut bytes = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        offsets.push(bytes.len());
        writeln!(bytes, "{} 0 obj", index + 1).unwrap();
        bytes.extend(object);
        bytes.extend(b"\nendobj\n");
    }
    let xref = bytes.len();
    write!(
        bytes,
        "xref\n0 {}\n0000000000 65535 f \n",
        offsets.len() + 1
    )
    .unwrap();
    for offset in offsets {
        writeln!(bytes, "{offset:010} 00000 n ").unwrap();
    }
    write!(
        bytes,
        "trailer\n<< /Root 1 0 R /Size {} >>\nstartxref\n{xref}\n%%EOF\n",
        objects.len() + 1
    )
    .unwrap();
    bytes
}

fn stream(dict: &str, data: &[u8]) -> Vec<u8> {
    let mut object = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
    object.extend(data);
    object.extend(b"\nendstream");
    object
}

fn image_samples(components: usize) -> Vec<u8> {
    let mut samples = Vec::new();
    for y in 0..480 {
        for x in 0..640 {
            for channel in 0..components {
                samples.push((25 + x / (5 + channel) + y / 10 + channel * 15) as u8);
            }
        }
    }
    samples
}

fn rewritten(bytes: &[u8], compress: bool) -> Vec<u8> {
    let mut doc = PdfDocument::from_bytes(bytes).unwrap();
    doc.rewrite_images(&BALANCED).unwrap();
    let mut options = PdfWriteOptions::default();
    options.set_garbage_level(1).set_compress(compress);
    let mut out = Vec::new();
    doc.write_to_with_options(&mut out, options).unwrap();
    out
}

#[test]
fn rewrite_images_shrinks_photo_pdf() {
    let photo = include_bytes!("../../../tests/fixtures/redact_scan_ocr.pdf");
    let original = PdfDocument::from_bytes(photo).unwrap();
    let out = rewritten(photo, true);
    assert!(
        out.len() * 10 <= photo.len() * 7,
        "{} -> {}",
        photo.len(),
        out.len()
    );
    assert_eq!(
        PdfDocument::from_bytes(&out).unwrap().page_count().unwrap(),
        original.page_count().unwrap()
    );
}

fn icc_bytes(header: &str) -> Vec<u8> {
    header
        .split(|ch: char| ch == ',' || ch.is_whitespace())
        .filter_map(|word| word.strip_prefix("0x"))
        .map(|hex| u8::from_str_radix(hex, 16).unwrap())
        .collect()
}

fn page_images(doc: &PdfDocument) -> PdfObject {
    doc.find_page(0)
        .unwrap()
        .get_dict("Resources")
        .unwrap()
        .unwrap()
        .get_dict("XObject")
        .unwrap()
        .unwrap()
}

fn render(doc: &PdfDocument, alpha: bool) -> Pixmap {
    doc.load_page(0)
        .unwrap()
        .to_pixmap(&Matrix::IDENTITY, &Colorspace::device_rgb(), alpha, true)
        .unwrap()
}

fn assert_render_error_below_four(before: &PdfDocument, after: &PdfDocument, label: &str) {
    let before = render(before, false);
    let after = render(after, false);
    assert_eq!(before.samples().len(), after.samples().len());
    let sum: usize = before
        .samples()
        .iter()
        .zip(after.samples())
        .map(|(a, b)| usize::from(a.abs_diff(*b)))
        .sum();
    let mean = sum as f64 / before.samples().len() as f64;
    assert!(mean < 4.0, "{label}: mean error {mean}");
}

#[test]
fn rewrite_keeps_icc_gray_and_cmyk() {
    let profiles = [
        (
            1,
            "DeviceGray",
            include_str!("../../mupdf-sys-patched/mupdf/source/fitz/icc/gray.icc.h"),
        ),
        (
            4,
            "DeviceRGB",
            include_str!("../../mupdf-sys-patched/mupdf/source/fitz/icc/cmyk.icc.h"),
        ),
    ];
    for (components, expected_space, header) in profiles {
        let mut profile = icc_bytes(header);
        // Yerleşik aygıt profiliyle aynı özetin kullanılmasını önler.
        profile[80..84].copy_from_slice(b"TEST");
        let original = pdf(&[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 144 108] /Contents 4 0 R /Resources << /XObject << /Im 5 0 R >> >> >>".to_vec(),
            stream("", b"q 144 0 0 108 0 0 cm /Im Do Q\n"),
            stream("/Type /XObject /Subtype /Image /Width 640 /Height 480 /BitsPerComponent 8 /ColorSpace [/ICCBased 6 0 R]", &image_samples(components)),
            stream(&format!("/N {components}"), &profile),
        ]);
        let before = PdfDocument::from_bytes(&original).unwrap();
        let out = rewritten(&original, true);
        let after = PdfDocument::from_bytes(&out).unwrap();
        let image = page_images(&after).get_dict_val(0).unwrap().unwrap();
        let colorspace = image.get_dict("ColorSpace").unwrap().unwrap();
        let filter = image.get_dict("Filter").unwrap().unwrap();
        assert_eq!(filter.as_name().unwrap(), b"DCTDecode");
        if let Some(profile) = colorspace.get_array(1).unwrap() {
            let count = profile.get_dict("N").unwrap().unwrap().as_int().unwrap();
            assert_eq!(count, if expected_space == "DeviceGray" { 1 } else { 3 });
        } else {
            assert_eq!(colorspace.as_name().unwrap(), expected_space.as_bytes());
        }
        assert_render_error_below_four(&before, &after, expected_space);
    }
}

#[test]
fn rewrite_keeps_device_cmyk() {
    let original = pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 144 108] /Contents 4 0 R /Resources << /XObject << /Im 5 0 R >> >> >>".to_vec(),
        stream("", b"q 144 0 0 108 0 0 cm /Im Do Q\n"),
        stream("/Type /XObject /Subtype /Image /Width 640 /Height 480 /BitsPerComponent 8 /ColorSpace /DeviceCMYK", &image_samples(4)),
    ]);
    let before = PdfDocument::from_bytes(&original).unwrap();
    let after = PdfDocument::from_bytes(&rewritten(&original, true)).unwrap();
    let image = page_images(&after).get_dict_val(0).unwrap().unwrap();
    let filter = image.get_dict("Filter").unwrap().unwrap();
    assert_eq!(filter.as_name().unwrap(), b"DCTDecode");
    let colorspace = image.get_dict("ColorSpace").unwrap().unwrap();
    if let Some(profile) = colorspace.get_array(1).unwrap() {
        assert_eq!(
            colorspace.get_array(0).unwrap().unwrap().as_name().unwrap(),
            b"ICCBased"
        );
        assert_eq!(profile.get_dict("N").unwrap().unwrap().as_int().unwrap(), 4);
        let alternate = profile.get_dict("Alternate").unwrap().unwrap();
        assert_eq!(alternate.as_name().unwrap(), b"DeviceCMYK");
    } else {
        assert_eq!(colorspace.as_name().unwrap(), b"DeviceCMYK");
    }
    assert_render_error_below_four(&before, &after, "DeviceCMYK");
}

#[test]
fn rewrite_skips_alpha_images() {
    let jpx = include_bytes!("../../../tests/fixtures/rewrite_rgba.jp2");
    let original = pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 8 8] /Contents 4 0 R /Resources << /XObject << /Im 5 0 R >> >> >>".to_vec(),
        stream("", b"q 8 0 0 8 0 0 cm /Im Do Q\n"),
        stream("/Type /XObject /Subtype /Image /Width 32 /Height 32 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /JPXDecode /SMaskInData 1", jpx),
    ]);
    let before = PdfDocument::from_bytes(&original).unwrap();
    let before = render(&before, true);
    assert_eq!(before.samples()[3], 0);
    assert_eq!(before.samples()[7 * 4 + 3], 128);

    let after = PdfDocument::from_bytes(&rewritten(&original, false)).unwrap();
    let image = page_images(&after).get_dict_val(0).unwrap().unwrap();
    assert_eq!(image.read_raw_stream().unwrap(), jpx);
    assert_eq!(render(&after, true).samples(), before.samples());
}

#[test]
fn rewrite_dpi_index_after_skipped_image() {
    let original = pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 154 120] /Contents 4 0 R /Resources << /XObject << /Spot 5 0 R /Photo 6 0 R >> >> >>".to_vec(),
        stream("", b"q 4 0 0 4 0 116 cm /Spot Do Q\nq 153.6 0 0 115.2 0 0 cm /Photo Do Q\n"),
        stream("/Type /XObject /Subtype /Image /Width 50 /Height 50 /BitsPerComponent 8 /ColorSpace [/Separation /TestInk /DeviceGray 7 0 R]", &[128; 50 * 50]),
        stream("/Type /XObject /Subtype /Image /Width 640 /Height 480 /BitsPerComponent 8 /ColorSpace /DeviceRGB", &image_samples(3)),
        b"<< /FunctionType 2 /Domain [0 1] /C0 [1] /C1 [0] /N 1 >>".to_vec(),
    ]);
    let after = PdfDocument::from_bytes(&rewritten(&original, true)).unwrap();
    let images = page_images(&after);
    let mut widths = [0, 1].map(|index| {
        images
            .get_dict_val(index)
            .unwrap()
            .unwrap()
            .get_dict("Width")
            .unwrap()
            .unwrap()
            .as_int()
            .unwrap()
    });
    widths.sort_unstable();
    assert_eq!(widths[0], 50);
    assert!(
        (304..=336).contains(&widths[1]),
        "photo width: {}",
        widths[1]
    );
}

#[test]
fn rewrite_options_validated() {
    let mut doc = PdfDocument::new();
    for options in [
        ImageRewriteOptions {
            target_dpi: 35,
            ..BALANCED
        },
        ImageRewriteOptions {
            target_dpi: 601,
            above_dpi: 602,
            ..BALANCED
        },
        ImageRewriteOptions {
            above_dpi: 150,
            ..BALANCED
        },
        ImageRewriteOptions {
            above_dpi: 149,
            ..BALANCED
        },
        ImageRewriteOptions {
            jpeg_quality: 0,
            ..BALANCED
        },
        ImageRewriteOptions {
            jpeg_quality: 101,
            ..BALANCED
        },
    ] {
        assert!(
            matches!(doc.rewrite_images(&options), Err(Error::InvalidArgument(_))),
            "above_dpi: {}, target_dpi: {}, jpeg_quality: {}",
            options.above_dpi,
            options.target_dpi,
            options.jpeg_quality
        );
    }
    for options in [
        ImageRewriteOptions {
            target_dpi: 36,
            above_dpi: 37,
            jpeg_quality: 1,
        },
        ImageRewriteOptions {
            target_dpi: 600,
            above_dpi: 601,
            jpeg_quality: 100,
        },
    ] {
        doc.rewrite_images(&options).unwrap();
    }
}

#[test]
fn rewrite_leaves_annotation_images() {
    let appearance = b"q\n1 0 0 1 0 0 cm   /Im Do\nQ\n";
    let samples = image_samples(3);
    let original = pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 144 108] /Contents 4 0 R /Annots [5 0 R] >>".to_vec(),
        stream("", b""),
        b"<< /Type /Annot /Subtype /Stamp /Rect [0 0 144 108] /AP << /N 6 0 R >> >>".to_vec(),
        stream("/Type /XObject /Subtype /Form /BBox [0 0 1 1] /Resources << /XObject << /Im 7 0 R >> >>", appearance),
        stream("/Type /XObject /Subtype /Image /Width 640 /Height 480 /BitsPerComponent 8 /ColorSpace /DeviceRGB", &samples),
    ]);
    let out = rewritten(&original, false);
    let doc = PdfDocument::from_bytes(&out).unwrap();
    let app = doc.new_indirect(6, 0).unwrap();
    assert_eq!(app.read_raw_stream().unwrap(), appearance);
    assert_eq!(
        doc.new_indirect(7, 0).unwrap().read_raw_stream().unwrap(),
        samples
    );
}

#[test]
fn objstms_option_writes_objstm() {
    let mut doc = PdfDocument::new();
    doc.new_page((144.0, 108.0)).unwrap();
    let mut options = PdfWriteOptions::default();
    options.set_use_objstms(true);
    let mut out = Vec::new();
    doc.write_to_with_options(&mut out, options).unwrap();
    let marker = b"/Type/ObjStm";
    let marker_spaced = b"/Type /ObjStm";
    assert!(
        out.windows(marker.len()).any(|w| w == marker)
            || out.windows(marker_spaced.len()).any(|w| w == marker_spaced)
    );
}

#[test]
fn write_jpeg_roundtrip() {
    let mut pixmap = Pixmap::new_with_w_h(&Colorspace::device_rgb(), 32, 24, false).unwrap();
    pixmap.clear_with(123).unwrap();
    pixmap.set_resolution(150, 300);
    for (quality, sampling) in [(80, 0x22), (90, 0x22), (91, 0x11)] {
        let mut jpeg = Vec::new();
        pixmap.write_jpeg(&mut jpeg, quality).unwrap();
        assert!(jpeg.starts_with(&[0xff, 0xd8, 0xff]));
        let image = Image::from_bytes(&jpeg).unwrap();
        assert_eq!((image.width(), image.height()), (32, 24));
        assert_eq!(image.resolution(), (150, 300));
        let sof = jpeg.windows(2).position(|w| w == [0xff, 0xc2]).unwrap();
        assert_eq!(jpeg[sof + 11], sampling);
    }
}

fn three_page_tiff(sizes: &[(u32, u32)], with_pixels: bool) -> Vec<u8> {
    const ENTRIES: u16 = 9;
    const IFD_LEN: u32 = 2 + 12 * ENTRIES as u32 + 4;
    let mut tiff = b"II\x2a\x00\x08\x00\x00\x00".to_vec();
    let mut strip = 8 + IFD_LEN * sizes.len() as u32;
    for (index, &(w, h)) in sizes.iter().enumerate() {
        tiff.extend(ENTRIES.to_le_bytes());
        for (tag, kind, value) in [
            (256u16, 4u16, w),
            (257, 4, h),
            (258, 3, 8),
            (259, 3, 1),
            (262, 3, 1),
            (273, 4, strip),
            (277, 3, 1),
            (278, 4, h),
            (279, 4, w * h),
        ] {
            tiff.extend(tag.to_le_bytes());
            tiff.extend(kind.to_le_bytes());
            tiff.extend(1u32.to_le_bytes());
            tiff.extend(value.to_le_bytes());
        }
        let next = if index + 1 == sizes.len() {
            0
        } else {
            8 + IFD_LEN * (index as u32 + 1)
        };
        tiff.extend(next.to_le_bytes());
        strip += w * h;
    }
    if with_pixels {
        tiff.resize(strip as usize, 100);
    }
    tiff
}

#[test]
fn tiff_subimages_counted_and_sized() {
    let sizes = [(2, 3), (4, 5), (6, 7)];
    let tiff = three_page_tiff(&sizes, true);
    let metadata_only = three_page_tiff(&sizes, false);
    assert_eq!(Image::tiff_subimage_count(&tiff).unwrap(), 3);
    for (index, size) in sizes.into_iter().enumerate() {
        assert_eq!(
            Image::tiff_subimage_size(&metadata_only, index).unwrap(),
            size
        );
        let image = Image::from_tiff_subimage(&tiff, index).unwrap();
        assert_eq!((image.width(), image.height()), size);
    }
    assert!(Image::tiff_subimage_size(&tiff, 3).is_err());
    assert!(Image::from_tiff_subimage(&tiff, usize::MAX).is_err());
}

#[cfg(windows)]
#[test]
fn crypt_random_uses_os_rng() {
    use std::sync::{Arc, Barrier};
    use std::thread;

    use mupdf::pdf::Encryption;

    let barrier = Arc::new(Barrier::new(2));
    let handles = std::array::from_fn::<_, 2, _>(|_| {
        let barrier = Arc::clone(&barrier);
        thread::spawn(move || {
            let contents = b"0 0 72 72 re f\n";
            let original = pdf(&[
                b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
                b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
                b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 72 72] /Contents 4 0 R >>".to_vec(),
                stream("", contents),
            ]);
            let doc = PdfDocument::from_bytes(&original).unwrap();
            let mut options = PdfWriteOptions::default();
            options
                .set_encryption(Encryption::Aes256)
                .set_owner_password("owner")
                .set_user_password("user");
            barrier.wait();
            let mut out = Vec::new();
            doc.write_to_with_options(&mut out, options).unwrap();
            let mut saved = PdfDocument::from_bytes(&out).unwrap();
            assert!(saved.needs_password().unwrap());
            assert!(saved.authenticate("user").unwrap());
            let encryption = saved
                .trailer()
                .unwrap()
                .get_dict("Encrypt")
                .unwrap()
                .unwrap();
            assert_eq!(
                encryption.get_dict("R").unwrap().unwrap().as_int().unwrap(),
                6
            );
            let ids = saved.trailer().unwrap().get_dict("ID").unwrap().unwrap();
            let id = ids.get_array(0).unwrap().unwrap().as_bytes().unwrap();
            let page = saved.find_page(0).unwrap();
            let contents = page.get_dict("Contents").unwrap().unwrap();
            let number = contents.as_indirect().unwrap();
            let obj = format!("\n{number} 0 obj");
            let start = out
                .windows(obj.len())
                .position(|w| w == obj.as_bytes())
                .unwrap();
            let stream = b"\nstream\n";
            let data = &out[start..];
            let start = data
                .windows(stream.len())
                .position(|w| w == stream)
                .unwrap()
                + stream.len();
            let length = contents
                .get_dict("Length")
                .unwrap()
                .unwrap()
                .as_int()
                .unwrap() as usize;
            (id, data[start..start + length].to_vec())
        })
    });
    let [(id_a, encrypted_a), (id_b, encrypted_b)] = handles.map(|handle| handle.join().unwrap());
    assert_ne!(id_a, id_b);
    assert_ne!(encrypted_a, encrypted_b);
}
