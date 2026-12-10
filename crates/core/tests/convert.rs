use mupdf::pdf::PdfDocument;
use mupdf::{Colorspace, Image, ImageFormat, Pixmap, Size};
use pdf_core::convert::{
    images_to_pdf, pdf_to_images, pdfs_to_images, probe_image, ImageFormat3a, ImageKind,
    InputOutcome, PageSize, PdfInput,
};
use pdf_core::{CoreError, Document};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::Barrier;

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let path = std::env::temp_dir().join(format!(
            "yadatas-convert-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn pdf(path: &Path, sizes: &[Size]) {
    let mut doc = PdfDocument::new();
    for &size in sizes {
        doc.new_page(size).unwrap();
    }
    doc.write_to(&mut File::create(path).unwrap()).unwrap();
}

fn outputs(dir: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    paths.sort();
    paths
}

#[test]
fn cancel_mid_file_leaves_no_partial() {
    let temp = Temp::new();
    let input = temp.0.join("input.pdf");
    pdf(&input, &[Size::new(72., 72.); 3]);
    let cancel = AtomicBool::new(false);
    let result = pdf_to_images(
        &input,
        None,
        &[],
        96,
        ImageFormat3a::Png,
        &temp.0,
        "test",
        &cancel,
        &mut |done, total| {
            assert_eq!(total, 3);
            if done == 2 {
                let paths = outputs(&temp.0);
                assert!(paths
                    .iter()
                    .any(|p| p.extension().is_some_and(|ext| ext == "tmp")
                        && p.metadata().unwrap().len() > 0));
                assert!(temp.0.join("test-sayfa-01.png").exists());
                cancel.store(true, Relaxed);
            }
        },
    )
    .unwrap();
    assert!(result.cancelled);
    assert!(result.failed.is_empty());
    assert_eq!(result.files, [temp.0.join("test-sayfa-01.png")]);
    assert_eq!(outputs(&temp.0), [input, temp.0.join("test-sayfa-01.png")]);
}

#[test]
fn concurrent_same_name_both_kept() {
    let temp = Temp::new();
    let a = temp.0.join("a.pdf");
    let b = temp.0.join("b.pdf");
    pdf(&a, &[Size::new(72., 72.)]);
    pdf(&b, &[Size::new(144., 72.)]);
    let barrier = Barrier::new(2);
    let paths = std::thread::scope(|scope| {
        let run = |path: &Path| {
            pdf_to_images(
                path,
                None,
                &[],
                96,
                ImageFormat3a::Png,
                &temp.0,
                "same",
                &AtomicBool::new(false),
                &mut |done, _| {
                    if done == 1 {
                        barrier.wait();
                    }
                },
            )
            .unwrap()
            .files
        };
        let (a, b) = (&a, &b);
        let first = scope.spawn(move || run(a));
        let second = scope.spawn(move || run(b));
        [first.join().unwrap(), second.join().unwrap()]
    });
    assert_ne!(paths[0], paths[1]);
    let widths = paths.map(|files| {
        Image::from_bytes(&fs::read(&files[0]).unwrap())
            .unwrap()
            .width()
    });
    assert_eq!(widths, [96, 192]);
    assert_eq!(outputs(&temp.0).len(), 4);
}

fn png(path: &Path, w: i32, h: i32, dpi: i32) {
    let mut pix = Pixmap::new_with_w_h(&Colorspace::device_rgb(), w, h, false).unwrap();
    pix.clear_with(0).unwrap();
    pix.set_resolution(dpi, dpi);
    pix.write_to(&mut File::create(path).unwrap(), ImageFormat::PNG)
        .unwrap();
}

fn tiff(path: &Path, sizes: &[(u32, u32)]) {
    let mut encoder = tiff::encoder::TiffEncoder::new(File::create(path).unwrap()).unwrap();
    for &(w, h) in sizes {
        encoder
            .write_image::<tiff::encoder::colortype::RGB8>(w, h, &vec![42; (w * h * 3) as usize])
            .unwrap();
    }
}

fn assert_image_header(kind: ImageKind, header: &[u8]) {
    let temp = Temp::new();
    let path = temp.0.join("camera.jpg");
    fs::write(&path, header).unwrap();
    let data = probe_image(&path).unwrap();
    assert_eq!((data.kind, data.width, data.height), (kind, 4, Some(3)));
    assert_eq!((data.frames, data.bytes), (1, header.len() as u64));
}

#[test]
fn image_probe_jpeg_seeks_past_app_segment() {
    let mut header = b"\xff\xd8\xff\xe0\x40\x00".to_vec();
    header.resize(2 + 2 + 0x4000, 0);
    header.extend_from_slice(b"\x42\xff\0\x43\xff\xff\xc2\0\x0b\x08\0\x03\0\x04\x01\x01\x11\0");
    assert_image_header(ImageKind::Jpeg, &header);
}

#[test]
fn image_probe_jpeg_handles_dnl_and_jpeg_ls() {
    let temp = Temp::new();
    let path = temp.0.join("camera.jpg");
    let mut header = b"\xff\xd8\xff\xc0\0\x0b\x08\0\0\0\x04\x01\x01\x11\0".to_vec();
    fs::write(&path, &header).unwrap();
    let data = probe_image(&path).unwrap();
    assert_eq!(
        (data.kind, data.width, data.height),
        (ImageKind::Jpeg, 4, None)
    );
    header[3] = 0xf7;
    fs::write(&path, &header).unwrap();
    let error = probe_image(&path).unwrap_err();
    assert_eq!(error.code, CoreError::ImageUnsupported);
    assert_eq!(error.format, Some("JPEG-LS"));
}

#[test]
fn image_probe_jpeg_bounds_marker_walk_and_resync() {
    let temp = Temp::new();
    let path = temp.0.join("camera.jpg");
    let frame = b"\xff\xc0\0\x0b\x08\0\x03\0\x04\x01\x01\x11\0";
    for prefix in [
        b"\xff\xe0\0\x02".repeat(4096),
        vec![0xff; 65_536],
        b"\xff\xda\0\x02".to_vec(),
    ] {
        fs::write(&path, [b"\xff\xd8".as_slice(), &prefix, frame].concat()).unwrap();
        assert_eq!(probe_image(&path).unwrap_err().code, CoreError::ImageInvalid);
    }
}

#[test]
fn image_probe_png_uses_ihdr() {
    assert_image_header(
        ImageKind::Png,
        b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x04\0\0\0\x03",
    );
}

#[test]
fn image_probe_gif_uses_screen_descriptor() {
    assert_image_header(ImageKind::Gif, b"GIF89a\x04\0\x03\0");
}

#[test]
fn image_probe_bmp_uses_dib_dimensions() {
    assert_image_header(
        ImageKind::Bmp,
        b"BM\0\0\0\0\0\0\0\0\0\0\0\0\x0c\0\0\0\x04\0\x03\0",
    );
    let mut header = *b"BM\0\0\0\0\0\0\0\0\0\0\0\0\x28\0\0\0\x04\0\0\0\xfd\xff\xff\xff";
    for size in [16, 17, 40, 63, 65, 123, 124] {
        header[14] = size;
        assert_image_header(ImageKind::Bmp, &header);
    }
}

#[test]
fn image_probe_tiff_reports_first_page_dimensions_and_frame_count() {
    let temp = Temp::new();
    let path = temp.0.join("scan.tif");
    tiff(&path, &[(4, 3), (8, 7)]);
    let data = probe_image(&path).unwrap();
    assert_eq!(
        (data.kind, data.width, data.height, data.frames),
        (ImageKind::Tiff, 4, Some(3), 2)
    );
    assert_eq!(data.bytes, path.metadata().unwrap().len());
}

#[test]
fn image_probe_rejects_oversized_and_renamed_non_images() {
    let temp = Temp::new();
    let path = temp.0.join("camera.jpg");
    fs::write(&path, b"not an image").unwrap();
    let error = probe_image(&path).unwrap_err();
    assert_eq!(error.code, CoreError::ImageUnsupported);
    assert_eq!(error.format, None);
    fs::write(&path, b"RIFF\x04\0\0\0WEBP").unwrap();
    let error = probe_image(&path).unwrap_err();
    assert_eq!(error.code, CoreError::ImageUnsupported);
    assert_eq!(error.format, Some("WebP"));
    let mut oversized = File::create(&path).unwrap();
    oversized.write_all(b"\x89PNG\r\n\x1a\n").unwrap();
    oversized.set_len(500 * 1024 * 1024 + 1).unwrap();
    drop(oversized);
    assert_eq!(probe_image(&path).unwrap_err().code, CoreError::FileTooLarge);
}

#[test]
fn combined_pdf_cancel_keeps_failures_and_emits_no_success() {
    let temp = Temp::new();
    let bad = temp.0.join("bad.png");
    fs::write(&bad, b"\x89PNG\r\n\x1a\n").unwrap();
    let first = temp.0.join("first.tif");
    tiff(&first, &[(4, 3), (3, 4)]);
    let unfinished = temp.0.join("unfinished.tif");
    tiff(&unfinished, &[(8, 7), (7, 8)]);
    let cancel = AtomicBool::new(false);
    let mut events = Vec::new();
    let result = images_to_pdf(
        &[bad, first, unfinished],
        PageSize::Native,
        &temp.0.join("output.pdf"),
        &cancel,
        &mut |event| {
            if event.file == 2 && event.done == 1 {
                cancel.store(true, Relaxed);
            }
            events.push(event);
        },
    )
    .unwrap();
    assert!(result.cancelled);
    assert!(result.files.is_empty());
    assert!(matches!(
        events
            .iter()
            .find(|e| e.file == 0 && e.outcome.is_some())
            .unwrap()
            .outcome,
        Some(InputOutcome::Failed {
            error: CoreError::ImageInvalid,
            page: Some(0)
        })
    ));
    assert!(events
        .iter()
        .any(|e| (e.file, e.done, e.total) == (1, 2, 2)));
    assert!(!events
        .iter()
        .any(|e| matches!(e.outcome, Some(InputOutcome::Done { .. }))));
    assert!(events.iter().any(|e| e.file == 2));
    assert!(!events.iter().any(|e| e.file == 2 && e.outcome.is_some()));
}

#[test]
fn combined_pdf_emits_success_only_after_publication() {
    let temp = Temp::new();
    let first = temp.0.join("first.png");
    let second = temp.0.join("second.png");
    png(&first, 4, 3, 96);
    png(&second, 8, 7, 96);
    let cancel = AtomicBool::new(false);
    let out = temp.0.join("output.pdf");
    let mut completed = Vec::new();
    let mut last_page_seen = false;
    let result = images_to_pdf(
        &[first.clone(), second.clone()],
        PageSize::Native,
        &out,
        &cancel,
        &mut |event| {
            if matches!(event.outcome, Some(InputOutcome::Done { .. })) {
                assert!(last_page_seen);
                assert!(out.is_file());
                completed.push(event.file);
            } else if event.file == 1 && event.done == 1 {
                last_page_seen = true;
                assert!(!out.exists());
            }
        },
    )
    .unwrap();
    assert_eq!(result.files, vec![out]);
    assert_eq!(completed, [0, 1]);

    let result = images_to_pdf(
        &[first, second],
        PageSize::Native,
        &temp.0.join("missing").join("output.pdf"),
        &cancel,
        &mut |event| {
            assert!(!matches!(event.outcome, Some(InputOutcome::Done { .. })));
        },
    )
    .unwrap();
    assert!(result.files.is_empty());
    assert_eq!(result.failed.len(), 1);
}

fn image_pdf(
    inputs: &[PathBuf],
    size: PageSize,
    target: &Path,
) -> pdf_core::convert::ConvertResult {
    images_to_pdf(inputs, size, target, &AtomicBool::new(false), &mut |_| {}).unwrap()
}

fn render(
    input: &Path,
    dir: &Path,
    pages: &[u32],
    dpi: u16,
    format: ImageFormat3a,
) -> pdf_core::convert::ConvertResult {
    pdf_to_images(
        input,
        None,
        pages,
        dpi,
        format,
        dir,
        "rapor",
        &AtomicBool::new(false),
        &mut |_, _| {},
    )
    .unwrap()
}

#[test]
fn images_to_a4_fit_and_orientation() {
    let temp = Temp::new();
    let landscape = temp.0.join("landscape.png");
    let portrait = temp.0.join("portrait.png");
    let target = temp.0.join("both.pdf");
    png(&landscape, 200, 100, 96);
    png(&portrait, 100, 200, 96);
    let result = image_pdf(&[landscape, portrait], PageSize::A4, &target);
    assert_eq!(result.files, [target.clone()]);
    assert!(result.failed.is_empty());
    let doc = Document::open(&target, None).unwrap();
    for (index, w, h) in [(0, 842, 595), (1, 595, 842)] {
        let page = doc.render_page(index, 1.).unwrap();
        assert_eq!((page.width, page.height), (w, h));
        let pixel = |x, y| page.rgba[((y * w + x) * 4) as usize];
        assert_eq!(pixel(w / 2, h / 2), 0);
        assert_eq!(pixel(33, h / 2), 255);
        assert_eq!(pixel(w / 2, 33), 255);
        let fitted_edge = if index == 0 {
            pixel(35, h / 2)
        } else {
            pixel(w / 2, 35)
        };
        assert_eq!(fitted_edge, 0);
    }
}

#[test]
fn native_size_pages_match_images() {
    let temp = Temp::new();
    let a = temp.0.join("one.png");
    let b = temp.0.join("two.png");
    let target = temp.0.join("both.pdf");
    png(&a, 120, 80, 96);
    png(&b, 150, 300, 150);
    assert_eq!(
        image_pdf(&[a, b], PageSize::Native, &target).files,
        [target.clone()]
    );
    let doc = Document::open(&target, None).unwrap();
    assert_eq!(
        doc.page_size(0).unwrap(),
        pdf_core::SizePt {
            width: 90.,
            height: 60.
        }
    );
    assert_eq!(
        doc.page_size(1).unwrap(),
        pdf_core::SizePt {
            width: 72.,
            height: 144.
        }
    );
}

#[test]
fn multipage_tiff_each_page() {
    let temp = Temp::new();
    let input = temp.0.join("scan.tif");
    let output = temp.0.join("out.pdf");
    tiff(&input, &[(40, 30), (20, 50), (10, 15)]);
    assert_eq!(
        image_pdf(&[input], PageSize::Letter, &output).files,
        [output.clone()]
    );
    let doc = Document::open(&output, None).unwrap();
    assert_eq!(doc.page_count(), 3);
    assert_eq!(
        doc.page_size(0).unwrap(),
        pdf_core::SizePt {
            width: 792.,
            height: 612.
        }
    );
    assert_eq!(
        doc.page_size(1).unwrap(),
        pdf_core::SizePt {
            width: 612.,
            height: 792.
        }
    );
}

#[test]
fn unsupported_heic_reported() {
    let temp = Temp::new();
    let input = temp.0.join("input.heic");
    fs::write(&input, b"\x00\x00\x00\x18ftypheic").unwrap();
    let result = image_pdf(
        std::slice::from_ref(&input),
        PageSize::A4,
        &temp.0.join("out.pdf"),
    );
    assert_eq!(result.skipped, [input]);
    assert!(result.files.is_empty());
    assert!(result.failed.is_empty());
}

fn sparse_input(path: &Path, header: &[u8], len: u64) {
    let mut file = File::create(path).unwrap();
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        use std::os::windows::io::AsRawHandle;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn DeviceIoControl(
                file: *mut c_void,
                code: u32,
                input: *const c_void,
                input_len: u32,
                output: *mut c_void,
                output_len: u32,
                returned: *mut u32,
                overlapped: *mut c_void,
            ) -> i32;
        }
        const FSCTL_SET_SPARSE: u32 = 0x900c4;
        // Seyrek işaretlemesi, testin disk alanını dosya boyutu kadar büyütmez.
        let ok = unsafe {
            DeviceIoControl(
                file.as_raw_handle(),
                FSCTL_SET_SPARSE,
                std::ptr::null(),
                0,
                std::ptr::null_mut(),
                0,
                &mut 0,
                std::ptr::null_mut(),
            )
        };
        assert_ne!(ok, 0, "{}", std::io::Error::last_os_error());
    }
    file.write_all(header).unwrap();
    file.set_len(len).unwrap();
}

#[test]
fn huge_non_image_skipped_without_read() {
    let temp = Temp::new();
    let input = temp.0.join("video.jpg");
    sparse_input(&input, b"not an image", 3 * 1024 * 1024 * 1024);
    let result = image_pdf(
        std::slice::from_ref(&input),
        PageSize::A4,
        &temp.0.join("out.pdf"),
    );
    assert_eq!(result.skipped, [input]);
    assert!(result.failed.is_empty());
    assert!(result.files.is_empty());
}

#[test]
fn image_over_500mb_refused() {
    let temp = Temp::new();
    let input = temp.0.join("huge.png");
    let next = temp.0.join("normal.png");
    let out = temp.0.join("out.pdf");
    png(&next, 20, 10, 96);
    sparse_input(&input, &fs::read(&next).unwrap(), 500 * 1024 * 1024 + 1);
    let result = image_pdf(&[input.clone(), next], PageSize::A4, &out);
    assert!(result.skipped.is_empty());
    assert_eq!(result.failed.len(), 1);
    assert_eq!(result.failed[0].0, input);
    assert_eq!(result.failed[0].1, None);
    assert_eq!(result.failed[0].2, CoreError::FileTooLarge);
    assert_eq!(result.files, [out.clone()]);
    assert_eq!(Document::open(&out, None).unwrap().page_count(), 1);
}

#[test]
fn directory_image_input_is_invalid_and_next_input_converts() {
    let temp = Temp::new();
    let input = temp.0.join("folder.png");
    fs::create_dir(&input).unwrap();
    let next = temp.0.join("normal.png");
    png(&next, 20, 10, 96);
    let out = temp.0.join("out.pdf");
    let result = image_pdf(&[input.clone(), next], PageSize::A4, &out);
    assert_eq!(result.failed, [(input, None, CoreError::ImageInvalid)]);
    assert!(result.skipped.is_empty());
    assert_eq!(result.files, [out]);
}

#[test]
fn pdf_to_png_names_and_dpi() {
    let temp = Temp::new();
    let input = temp.0.join("input.pdf");
    pdf(&input, &[Size::A4; 100]);
    let result = render(&input, &temp.0, &[0, 99], 150, ImageFormat3a::Png);
    assert_eq!(
        result.files,
        [
            temp.0.join("rapor-sayfa-001.png"),
            temp.0.join("rapor-sayfa-100.png")
        ]
    );
    for path in result.files {
        let image = Image::from_bytes(&fs::read(path).unwrap()).unwrap();
        assert_eq!(
            (image.width(), image.height(), image.resolution()),
            (1240, 1754, (150, 150))
        );
        assert_eq!(image.n(), 3);
    }
}

#[test]
fn rotated_pdf_page_swaps_image_dimensions() {
    let temp = Temp::new();
    let input = temp.0.join("rotated.pdf");
    let mut doc = PdfDocument::new();
    doc.new_page(Size::new(144., 72.)).unwrap();
    doc.load_pdf_page(0).unwrap().set_rotation(90).unwrap();
    doc.write_to(&mut File::create(&input).unwrap()).unwrap();
    let result = render(&input, &temp.0, &[], 96, ImageFormat3a::Png);
    let image = Image::from_bytes(&fs::read(&result.files[0]).unwrap()).unwrap();
    assert_eq!((image.width(), image.height()), (96, 192));
}

#[test]
fn pdf_conversion_dpi_bounds() {
    for dpi in [0, 71, 601, u16::MAX] {
        assert_eq!(
            pdf_core::convert::validate_dpi(dpi),
            Err(CoreError::InvalidDpi)
        );
    }
    let temp = Temp::new();
    let input = temp.0.join("input.pdf");
    pdf(&input, &[Size::new(72., 72.)]);
    for dpi in [72, 600] {
        let result = render(&input, &temp.0, &[], dpi, ImageFormat3a::Png);
        let image = Image::from_bytes(&fs::read(&result.files[0]).unwrap()).unwrap();
        assert_eq!(image.width(), u32::from(dpi));
    }
}

#[test]
fn pdf_to_jpeg_quality_signature() {
    let temp = Temp::new();
    let input = temp.0.join("input.pdf");
    pdf(&input, &[Size::new(72., 72.)]);
    let result = render(&input, &temp.0, &[], 96, ImageFormat3a::Jpeg);
    assert_eq!(result.files, [temp.0.join("rapor-sayfa-01.jpg")]);
    let mut white = Pixmap::new_with_w_h(&Colorspace::device_rgb(), 96, 96, false).unwrap();
    white.clear_with(255).unwrap();
    white.set_resolution(96, 96);
    let mut expected = Vec::new();
    white.write_jpeg(&mut expected, 90).unwrap();
    let bytes = fs::read(&result.files[0]).unwrap();
    assert!(bytes.starts_with(b"\xff\xd8\xff"));
    assert_eq!(bytes, expected);
}

#[test]
fn pdf_to_tiff_single_multipage() {
    let temp = Temp::new();
    let input = temp.0.join("input.pdf");
    pdf(&input, &[Size::new(72., 144.), Size::new(144., 72.)]);
    let result = render(
        &input,
        &temp.0,
        &[],
        96,
        ImageFormat3a::Tiff { single_file: true },
    );
    assert_eq!(result.files, [temp.0.join("rapor.tif")]);
    let mut reader = tiff::decoder::Decoder::new(File::open(&result.files[0]).unwrap()).unwrap();
    assert_eq!(reader.dimensions().unwrap(), (96, 192));
    assert_eq!(reader.colortype().unwrap(), tiff::ColorType::RGB(8));
    assert!(
        matches!(reader.read_image().unwrap(), tiff::decoder::DecodingResult::U8(data) if data.len() == 96 * 192 * 3)
    );
    reader.next_image().unwrap();
    assert_eq!(reader.dimensions().unwrap(), (192, 96));
    assert!(!reader.more_images());
}

#[test]
fn pdf_to_tiff_separate() {
    let temp = Temp::new();
    let input = temp.0.join("input.pdf");
    pdf(&input, &[Size::new(72., 144.); 2]);
    let result = render(
        &input,
        &temp.0,
        &[],
        96,
        ImageFormat3a::Tiff { single_file: false },
    );
    assert_eq!(
        result.files,
        [
            temp.0.join("rapor-sayfa-01.tif"),
            temp.0.join("rapor-sayfa-02.tif")
        ]
    );
    for path in result.files {
        let reader = tiff::decoder::Decoder::new(File::open(path).unwrap()).unwrap();
        assert!(!reader.more_images());
    }
}

#[test]
fn encrypted_pdf_needs_password() {
    use mupdf::pdf::document::{Encryption, PdfWriteOptions};
    let temp = Temp::new();
    let input = temp.0.join("locked.pdf");
    let mut doc = PdfDocument::new();
    doc.new_page(Size::new(72., 72.)).unwrap();
    let mut options = PdfWriteOptions::default();
    options
        .set_encryption(Encryption::Aes256)
        .set_owner_password("owner")
        .set_user_password("user");
    doc.write_to_with_options(&mut File::create(&input).unwrap(), options)
        .unwrap();
    let run = |password| {
        pdf_to_images(
            &input,
            password,
            &[],
            96,
            ImageFormat3a::Png,
            &temp.0,
            "out",
            &AtomicBool::new(false),
            &mut |_, _| {},
        )
    };
    assert_eq!(run(None).unwrap_err(), CoreError::NeedsPassword);
    assert_eq!(run(Some("bad")).unwrap_err(), CoreError::WrongPassword);
    assert_eq!(run(Some("user")).unwrap().files.len(), 1);
}

#[test]
fn page_over_pixel_limit_refused() {
    let temp = Temp::new();
    let input = temp.0.join("huge.pdf");
    pdf(&input, &[Size::A0]);
    let result = render(&input, &temp.0, &[], 300, ImageFormat3a::Png);
    assert!(result.files.is_empty());
    assert_eq!(
        result.failed,
        [(input, Some(0), CoreError::PageTooLarge { page: 0 })]
    );
}

#[test]
fn name_conflict_gets_suffix() {
    let temp = Temp::new();
    let input = temp.0.join("input.pdf");
    let existing = temp.0.join("rapor-sayfa-01.png");
    pdf(&input, &[Size::new(72., 72.)]);
    fs::write(&existing, b"original").unwrap();
    let result = render(&input, &temp.0, &[], 96, ImageFormat3a::Png);
    assert_eq!(result.files, [temp.0.join("rapor-sayfa-01 (2).png")]);
    assert_eq!(fs::read(existing).unwrap(), b"original");
}

#[test]
fn publish_never_replaces_existing_target() {
    let temp = Temp::new();
    let input = temp.0.join("input.pdf");
    let existing = temp.0.join("rapor-sayfa-01.png");
    pdf(&input, &[Size::new(72., 72.)]);
    let result = pdf_to_images(
        &input,
        None,
        &[],
        96,
        ImageFormat3a::Png,
        &temp.0,
        "rapor",
        &AtomicBool::new(false),
        &mut |_, _| {
            assert!(outputs(&temp.0)
                .iter()
                .any(|p| p.extension().is_some_and(|ext| ext == "tmp")));
            assert!(!existing.exists());
            fs::write(&existing, b"original bytes").unwrap();
        },
    )
    .unwrap();
    assert_eq!(fs::read(existing).unwrap(), b"original bytes");
    assert_eq!(result.files, [temp.0.join("rapor-sayfa-01 (2).png")]);
    assert!(fs::read(&result.files[0])
        .unwrap()
        .starts_with(b"\x89PNG\r\n\x1a\n"));
}

#[test]
fn big_second_tiff_page_refused_next_input_ok() {
    let temp = Temp::new();
    let input = temp.0.join("scan.tif");
    let next = temp.0.join("next.png");
    let output = temp.0.join("out.pdf");
    tiff(&input, &[(10, 20), (10, 20)]);
    let mut bytes = fs::read(&input).unwrap();
    assert_eq!(&bytes[..2], b"II");
    let le16 = |bytes: &[u8], at| u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap());
    let le32 =
        |bytes: &[u8], at| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
    let first = le32(&bytes, 4);
    let second = le32(&bytes, first + 2 + usize::from(le16(&bytes, first)) * 12);
    for index in 0..usize::from(le16(&bytes, second)) {
        let pos = second + 2 + index * 12;
        if matches!(le16(&bytes, pos), 256 | 257) {
            bytes[pos + 8..pos + 12].copy_from_slice(&20_000u32.to_le_bytes());
        }
    }
    fs::write(&input, bytes).unwrap();
    png(&next, 20, 10, 96);
    let result = image_pdf(&[input.clone(), next], PageSize::Native, &output);
    assert_eq!(
        result.failed,
        [(input, Some(1), CoreError::PageTooLarge { page: 1 })]
    );
    assert_eq!(result.files, [output.clone()]);
    let doc = Document::open(&output, None).unwrap();
    assert_eq!(doc.page_count(), 2);
    assert_eq!(doc.page_size(1).unwrap().width, 15.);
}

#[test]
fn partial_success_reported() {
    let temp = Temp::new();
    let input = temp.0.join("input.pdf");
    pdf(&input, &[Size::A0, Size::new(72., 72.)]);
    let result = render(&input, &temp.0, &[], 300, ImageFormat3a::Png);
    assert_eq!(result.files, [temp.0.join("rapor-sayfa-02.png")]);
    assert_eq!(
        result.failed,
        [(input.clone(), Some(0), CoreError::PageTooLarge { page: 0 })]
    );
    assert!(!result.cancelled);
    let single = render(
        &input,
        &temp.0,
        &[],
        300,
        ImageFormat3a::Tiff { single_file: true },
    );
    assert!(single.files.is_empty());
    assert_eq!(
        single.failed,
        [(input, Some(0), CoreError::PageTooLarge { page: 0 })]
    );
    assert_eq!(outputs(&temp.0).len(), 2);
}

#[test]
fn single_tiff_stops_at_first_failed_page() {
    let temp = Temp::new();
    let input = temp.0.join("input.pdf");
    pdf(&input, &[Size::new(72., 72.), Size::A0, Size::A0]);
    let mut steps = Vec::new();
    let result = pdf_to_images(
        &input,
        None,
        &[],
        300,
        ImageFormat3a::Tiff { single_file: true },
        &temp.0,
        "out",
        &AtomicBool::new(false),
        &mut |done, _| steps.push(done),
    )
    .unwrap();
    assert_eq!(steps, [1]);
    assert!(result.files.is_empty());
    assert_eq!(
        result.failed,
        [(input, Some(1), CoreError::PageTooLarge { page: 1 })]
    );
}

#[test]
fn same_named_pdfs_separate_folders() {
    let temp = Temp::new();
    let target = temp.0.join("out");
    fs::create_dir(&target).unwrap();
    let inputs = ["first", "second"].map(|folder| {
        let dir = temp.0.join(folder);
        fs::create_dir(&dir).unwrap();
        let path = dir.join("same.pdf");
        pdf(&path, &[Size::new(72., 72.)]);
        PdfInput {
            path,
            password: None,
            pages: Vec::new(),
        }
    });
    let result = pdfs_to_images(
        &inputs,
        96,
        ImageFormat3a::Png,
        &target,
        &AtomicBool::new(false),
        &mut |_| {},
    );
    assert_eq!(
        result.files,
        [
            target.join("same/same-sayfa-01.png"),
            target.join("same (2)/same-sayfa-01.png")
        ]
    );
}

#[test]
fn dpi_written_to_file() {
    use tiff::tags::Tag;
    let temp = Temp::new();
    let input = temp.0.join("input.pdf");
    pdf(&input, &[Size::new(50., 50.)]);
    let jpg = render(&input, &temp.0, &[], 300, ImageFormat3a::Jpeg);
    let image = Image::from_bytes(&fs::read(&jpg.files[0]).unwrap()).unwrap();
    assert_eq!(image.resolution(), (300, 300));
    let tif = render(
        &input,
        &temp.0,
        &[],
        150,
        ImageFormat3a::Tiff { single_file: true },
    );
    let mut reader = tiff::decoder::Decoder::new(File::open(&tif.files[0]).unwrap()).unwrap();
    assert_eq!(
        reader.get_tag_unsigned::<u16>(Tag::ResolutionUnit).unwrap(),
        2
    );
    assert_eq!(reader.get_tag_unsigned::<u16>(Tag::Compression).unwrap(), 8);
    for tag in [Tag::XResolution, Tag::YResolution] {
        assert!(matches!(
            reader.get_tag(tag).unwrap(),
            tiff::decoder::ifd::Value::Rational(150, 1)
        ));
    }
}

#[test]
fn cancel_single_tiff_before_publishing() {
    let temp = Temp::new();
    let input = temp.0.join("input.pdf");
    pdf(&input, &[Size::new(72., 72.); 3]);
    let cancel = AtomicBool::new(false);
    let result = pdf_to_images(
        &input,
        None,
        &[],
        96,
        ImageFormat3a::Tiff { single_file: true },
        &temp.0,
        "out",
        &cancel,
        &mut |done, _| {
            if done == 3 {
                cancel.store(true, Relaxed);
            }
        },
    )
    .unwrap();
    assert!(result.cancelled);
    assert!(result.failed.is_empty());
    assert!(result.files.is_empty());
    assert_eq!(outputs(&temp.0), [input]);
}

#[test]
fn animated_gif_keeps_first_frame() {
    let temp = Temp::new();
    let input = temp.0.join("animated.gif");
    let output = temp.0.join("out.pdf");
    let mut bytes = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff".to_vec();
    for pixel in [0x44, 0x4c] {
        bytes.extend(b"\x2c\x00\x00\x00\x00\x01\x00\x01\x00\x00");
        bytes.extend([2, 2, pixel, 1, 0]);
    }
    bytes.push(0x3b);
    fs::write(&input, bytes).unwrap();
    let result = image_pdf(&[input], PageSize::A4, &output);
    assert!(result.failed.is_empty());
    assert_eq!(result.files, [output.clone()]);
    let page = Document::open(&output, None)
        .unwrap()
        .render_page(0, 1.)
        .unwrap();
    let pixel = ((page.height / 2 * page.width + page.width / 2) * 4) as usize;
    assert_eq!(&page.rgba[pixel..pixel + 4], &[0, 0, 0, 255]);
}

#[test]
fn output_stem_cleans_windows_names_and_preserves_extension() {
    let temp = Temp::new();
    let name = pdf_core::convert::image_pdf_target(&temp.0, r" CO<N.no/t|es. ").unwrap();
    assert_eq!(name, temp.0.join("notes.pdf"));
    assert_eq!(
        pdf_core::convert::image_pdf_target(&temp.0, "?NUL").unwrap_err(),
        CoreError::InvalidName
    );
}

#[test]
fn long_output_name_keeps_page_suffix_and_extension() {
    let temp = Temp::new();
    let input = temp.0.join("input.pdf");
    pdf(&input, &[Size::new(72., 72.)]);
    let stem = "a".repeat(210);
    let run = || {
        pdf_to_images(
            &input,
            None,
            &[],
            96,
            ImageFormat3a::Png,
            &temp.0,
            &stem,
            &AtomicBool::new(false),
            &mut |_, _| {},
        )
        .unwrap()
        .files
        .remove(0)
    };
    for (path, suffix) in [(run(), "-sayfa-01.png"), (run(), "-sayfa-01 (2).png")] {
        let name = path.file_name().unwrap().to_str().unwrap();
        assert_eq!(name.len(), 200);
        assert!(name.ends_with(suffix));
    }
}

#[test]
fn native_page_size_cap_keeps_aspect_ratio() {
    let temp = Temp::new();
    let input = temp.0.join("wide.png");
    let out = temp.0.join("out.pdf");
    png(&input, 22_000, 110, 96);
    let result = image_pdf(&[input], PageSize::Native, &out);
    assert_eq!(result.files, [out.clone()]);
    let size = Document::open(&out, None).unwrap().page_size(0).unwrap();
    assert_eq!(size.width, 14_400.);
    assert!((size.height - 72.).abs() < 0.01);
}

#[test]
fn skipped_pdf_input_emits_progress() {
    let temp = Temp::new();
    let skipped = temp.0.join("input.png");
    let input = temp.0.join("input.pdf");
    pdf(&input, &[Size::new(72., 72.)]);
    let inputs = [skipped.clone(), input].map(|path| PdfInput {
        path,
        password: None,
        pages: vec![],
    });
    let mut steps = Vec::new();
    let result = pdfs_to_images(
        &inputs,
        96,
        ImageFormat3a::Png,
        &temp.0,
        &AtomicBool::new(false),
        &mut |event| steps.push(event),
    );
    assert_eq!(result.skipped, [skipped]);
    assert_eq!(result.files.len(), 1);
    assert_eq!(
        steps
            .iter()
            .map(|event| (event.file, event.done, event.total))
            .collect::<Vec<_>>(),
        [(0, 1, 1), (1, 0, 1), (1, 1, 1), (1, 1, 1)]
    );
    assert_eq!(steps[0].outcome, Some(InputOutcome::Skipped));
    assert_eq!(steps[2].outcome, None);
    assert_eq!(steps[3].outcome, Some(InputOutcome::Done { files: 1 }));
}
