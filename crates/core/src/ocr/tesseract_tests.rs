use super::tesseract::TesseractBackend;
use super::tests::real::{ink_bounds, render_line, TURKISH};
use super::{tesseract_backend, OcrBackend, OcrLang, OcrPage};
use crate::{CoreError, DocWorker};
use mupdf::pdf::PdfDocument;
use mupdf::Pixmap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

const NUMBERS: &str = "Tutar 1.250,75 TL 24.12.2026";

// Testler sırayla koşar: iptal testindeki süreler başka testi beklemeyi saymasın.
static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Image {
    bgra: Vec<u8>,
    width: u32,
    height: u32,
}

fn bgra(pixmap: &Pixmap) -> Image {
    Image {
        bgra: pixmap
            .samples()
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        width: pixmap.width(),
        height: pixmap.height(),
    }
}

fn blank(width: u32, height: u32) -> Image {
    Image {
        bgra: vec![255; width as usize * height as usize * 4],
        width,
        height,
    }
}

fn turkish() -> Box<dyn OcrBackend> {
    tesseract_backend(OcrLang::Tr).unwrap()
}

fn read(backend: &dyn OcrBackend, image: &Image) -> Result<OcrPage, CoreError> {
    backend.recognize(&image.bgra, image.width, image.height, &AtomicBool::new(false))
}

fn text(page: &OcrPage) -> String {
    let words: Vec<_> = page
        .lines
        .iter()
        .flat_map(|line| &line.words)
        .map(|word| word.text.as_str())
        .collect();
    words.join(" ")
}

fn assert_reads(backend: &dyn OcrBackend, line: &str) {
    assert_eq!(text(&read(backend, &bgra(&render_line(line, 0.))).unwrap()), line);
}

#[test]
fn reads_turkish_letters_and_numbers() {
    let _serial = serial();
    let backend = turkish();
    assert_reads(&*backend, TURKISH);
    assert_reads(&*backend, NUMBERS);
    let english = "The quick brown fox jumps over the lazy dog";
    assert_reads(&*tesseract_backend(OcrLang::En).unwrap(), english);
}

#[test]
fn word_boxes_are_within_three_pixels_of_the_ink() {
    let _serial = serial();
    let pixmap = render_line(TURKISH, 0.);
    let page = read(&*turkish(), &bgra(&pixmap)).unwrap();
    assert_eq!(page.lines.len(), 1);
    for word in &page.lines[0].words {
        let columns = word.rect[0] as usize - 4..word.rect[2] as usize + 4;
        let ink = ink_bounds(&pixmap, columns);
        assert!(
            word.rect.iter().zip(ink).all(|(a, b)| (a - b).abs() <= 3.),
            "{word:?}, ink {ink:?}"
        );
    }
}

#[test]
fn odd_images_do_not_break_the_next_page() {
    let _serial = serial();
    let backend = turkish();
    let mut noise = blank(1201, 901);
    let mut seed = 1u32;
    for byte in &mut noise.bgra {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        *byte = (seed >> 16) as u8;
    }
    for image in [
        blank(1000, 1400),
        blank(1, 1),
        blank(3, 2000),
        blank(2000, 3),
        blank(10_000, 3000),
        noise,
    ] {
        let size = (image.width, image.height);
        let result = read(&*backend, &image);
        eprintln!("{size:?}: {:?}", result.as_ref().map(|page| page.lines.len()));
        assert!(!matches!(result, Err(CoreError::Internal(_) | CoreError::OcrUnavailable)), "{size:?}");
        assert_reads(&*backend, NUMBERS);
    }
    assert_eq!(read(&*backend, &blank(0, 0)), Err(CoreError::ImageInvalid));
    assert_eq!(
        backend.recognize(&[255; 4], 2, 2, &AtomicBool::new(false)),
        Err(CoreError::ImageInvalid)
    );
    assert_eq!(
        backend.recognize(&[], 10_001, 1, &AtomicBool::new(false)),
        Err(CoreError::ImageTooLarge)
    );
}

fn timed(image: &Image, cancel: &AtomicBool) -> (Result<OcrPage, CoreError>, Instant) {
    let result = turkish().recognize(&image.bgra, image.width, image.height, cancel);
    (result, Instant::now())
}

#[test]
fn cancel_stops_recognition_and_waiting() {
    let _serial = serial();
    let backend = turkish();
    let line = bgra(&render_line(TURKISH, 0.));
    let dense = Image {
        bgra: line.bgra.repeat(7),
        width: line.width,
        height: line.height * 7,
    };
    // Boşa yakın sayfa, motor kurulum süresini gösterir.
    let start = Instant::now();
    read(&*backend, &blank(4, 4)).unwrap();
    let setup = start.elapsed();
    let start = Instant::now();
    assert_reads(&*backend, TURKISH);
    let one = start.elapsed();
    let start = Instant::now();
    let words = read(&*backend, &dense).unwrap().lines;
    assert_eq!(words.iter().map(|line| line.words.len()).sum::<usize>(), 7 * 4);
    let full = start.elapsed();
    eprintln!("setup {setup:?}, one line page {one:?}, seven line page {full:?}");

    let start = Instant::now();
    assert_eq!(
        backend.recognize(&dense.bgra, dense.width, dense.height, &AtomicBool::new(true)),
        Err(CoreError::Cancelled)
    );
    assert!(start.elapsed() < Duration::from_secs(1));

    // Tanıma sürerken ve kilidi beklerken iptal.
    let (first, second) = (AtomicBool::new(false), AtomicBool::new(false));
    std::thread::scope(|scope| {
        let working = scope.spawn(|| timed(&dense, &first));
        std::thread::sleep(full / 8);
        let waiting = scope.spawn(|| timed(&dense, &second));
        std::thread::sleep(full / 2);
        for (cancel, thread) in [(&second, waiting), (&first, working)] {
            let asked = Instant::now();
            cancel.store(true, Ordering::Relaxed);
            let (result, done) = thread.join().unwrap();
            let delay = done.saturating_duration_since(asked);
            eprintln!("cancelled after {delay:?}");
            assert_eq!(result, Err(CoreError::Cancelled));
            assert!(delay < Duration::from_secs(1), "{delay:?}");
        }
    });
    assert_reads(&*backend, NUMBERS);
}

#[test]
fn two_threads_share_the_engine() {
    let _serial = serial();
    std::thread::scope(|scope| {
        for line in [TURKISH, NUMBERS] {
            scope.spawn(move || {
                let backend = turkish();
                for _ in 0..3 {
                    assert_reads(&*backend, line);
                }
            });
        }
    });
}

#[test]
fn broken_data_reports_an_error_instead_of_aborting() {
    let _serial = serial();
    // Motor hatası sayacı süreç geneli: öteki sınamaların payı tükenmesin.
    if !in_child("broken_data_reports_an_error_instead_of_aborting", |_| {}) {
        return;
    }
    let broken = broken_backend();
    let image = bgra(&render_line(NUMBERS, 0.));
    for _ in 0..2 {
        assert!(matches!(read(&broken, &image), Err(CoreError::Internal(_))));
    }
    assert_reads(&*turkish(), NUMBERS);
}

/// Testi ayrı bir süreçte yeniden çalıştırır; o süreçte `true` döner.
fn in_child(name: &str, setup: impl FnOnce(&mut std::process::Command)) -> bool {
    const CHILD: &str = "YADATAS_TESS_CHILD";
    // Alt süreç hiç test koşmadan da başarıyla çıkar (ad değişirse): ana süreç bu izi arar.
    let marker = format!("alt süreçte koştu: {name}");
    if std::env::var_os(CHILD).is_some() {
        println!("{marker}");
        return true;
    }
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", "--nocapture", &format!("ocr::tesseract_tests::{name}")])
        .env(CHILD, "1");
    setup(&mut command);
    let output = command.output().unwrap();
    let printed = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success() && printed.contains(&marker), "{}\n{printed}{}", output.status, String::from_utf8_lossy(&output.stderr));
    false
}

fn broken_backend() -> TesseractBackend {
    let mut data = include_bytes!("../../tessdata/tur.traineddata").to_vec();
    // Başlık: bileşen sayısı, sonra konumlar; 17. bileşen LSTM. Bozulması ASSERT_HOST'a düşer.
    let at = 4 + 17 * 8;
    let lstm = i64::from_le_bytes(data[at..at + 8].try_into().unwrap()) as usize;
    data[lstm..lstm + 16].fill(0xFF);
    TesseractBackend {
        data: data.leak(),
        language: c"tur",
        max_errors: 5,
    }
}

#[test]
fn repeated_engine_errors_turn_the_engine_off() {
    let _serial = serial();
    // Sayaç süreç geneli olduğu için sınama ayrı bir süreçte yapılır.
    if !in_child("repeated_engine_errors_turn_the_engine_off", |_| {}) {
        return;
    }
    let (good, broken) = (turkish(), broken_backend());
    let image = bgra(&render_line(NUMBERS, 0.));
    for _ in 0..4 {
        assert!(matches!(read(&broken, &image), Err(CoreError::Internal(_))));
    }
    assert_reads(&*good, NUMBERS);
    assert!(matches!(read(&broken, &image), Err(CoreError::Internal(_))));
    assert_eq!(read(&*good, &image), Err(CoreError::OcrUnavailable));
    assert!(matches!(tesseract_backend(OcrLang::Tr), Err(CoreError::OcrUnavailable)));
}

#[test]
fn background_engine_is_refused_before_explicit_jobs_are() {
    let _serial = serial();
    if !in_child("background_engine_is_refused_before_explicit_jobs_are", |_| {}) {
        return;
    }
    let (background, broken) = (super::tesseract::background_tesseract(OcrLang::Tr).unwrap(), broken_backend());
    let image = bgra(&render_line(NUMBERS, 0.));
    assert!(read(&broken, &image).is_err());
    assert_reads(&*background, NUMBERS);
    assert!(read(&broken, &image).is_err());
    assert_eq!(read(&*background, &image), Err(CoreError::OcrUnavailable));
    assert!(matches!(super::tesseract::background_tesseract(OcrLang::Tr), Err(CoreError::OcrUnavailable)));
    assert_reads(&*turkish(), NUMBERS);
}

#[test]
fn embedded_data_ignores_working_folder_and_tessdata_prefix() {
    let _serial = serial();
    // Her zaman false dönen dosya okuyucusu bu sınamanın kapsamında değildir.
    let dir = std::env::temp_dir().join(format!("yadatas-Çağrı-İğne-{}", std::process::id()));
    let child = in_child(
        "embedded_data_ignores_working_folder_and_tessdata_prefix",
        |command| {
            std::fs::create_dir_all(dir.join("tur")).unwrap();
            for name in ["tur.traineddata", "tur/tur.traineddata"] {
                std::fs::write(dir.join(name), "bozuk").unwrap();
            }
            // Ortam ve çalışma klasörü süreç geneli olduğu için sınama ayrı bir süreçte yapılır.
            command.env("TESSDATA_PREFIX", &dir).current_dir(&dir);
        },
    );
    if child {
        assert_reads(&*turkish(), TURKISH);
    } else {
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[test]
fn language_data_is_the_expected_file() {
    let _serial = serial();
    use ::windows::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};
    for (data, expected) in [
        (
            &include_bytes!("../../tessdata/tur.traineddata")[..],
            "7393381111e1152420fc4092cb44eef4237580d21b92bf30d7d221aad192c6b7",
        ),
        (
            &include_bytes!("../../tessdata/eng.traineddata")[..],
            "7d4322bd2a7749724879683fc3912cb542f19906c83bcc1a52132556427170b2",
        ),
    ] {
        let mut hash = [0; 32];
        unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut hash) }
            .ok()
            .unwrap();
        let hex: String = hash.iter().map(|byte| format!("{byte:02x}")).collect();
        assert_eq!(hex, expected);
    }
}

fn line_texts(page: &OcrPage) -> Vec<String> {
    page.lines
        .iter()
        .map(|line| {
            let words: Vec<_> = line.words.iter().map(|word| word.text.as_str()).collect();
            words.join(" ")
        })
        .collect()
}

#[test]
fn two_columns_are_read_one_after_the_other() {
    let _serial = serial();
    const LEFT: [&str; 6] = [
        "Davacı vekili geldi",
        "Kira bedeli ödendi",
        "Süre uzatımı istendi",
        "Tanıklar dinlendi",
        "Rapor dosyaya girdi",
        "Duruşma ertelendi",
    ];
    const RIGHT: [&str; 6] = [
        "Mahkeme karar verdi",
        "Ödeme emri gönderildi",
        "İtiraz süresi doldu",
        "Bilirkişi atandı",
        "Ücret davalıdan alındı",
        "Gerekçe sonra yazıldı",
    ];
    // Her satır görüntüsünden yazının olduğu şerit kesilip iki sütun yan yana dizilir.
    const BAND: std::ops::Range<usize> = 105..215;
    const COLUMN: usize = 1150;
    let mut page = blank(2 * COLUMN as u32 + 100, (LEFT.len() * BAND.len()) as u32 + 100);
    let stride = page.width as usize * 4;
    for (column, texts) in [LEFT, RIGHT].iter().enumerate() {
        for (row, text) in texts.iter().enumerate() {
            let line = bgra(&render_line(text, 0.));
            for (y, source) in BAND.enumerate() {
                let to = (50 + row * BAND.len() + y) * stride + (50 + column * COLUMN) * 4;
                let from = source * line.width as usize * 4;
                page.bgra[to..to + COLUMN * 4].copy_from_slice(&line.bgra[from..from + COLUMN * 4]);
            }
        }
    }
    let read = read(&*turkish(), &page).unwrap();
    assert_eq!(line_texts(&read), [LEFT, RIGHT].concat());
}

#[test]
fn sideways_page_is_read_after_the_user_rotates_it() {
    let _serial = serial();
    let pixmap = render_line(TURKISH, 0.);
    let mut doc = PdfDocument::new();
    let page = doc.new_page((110., 420.)).unwrap();
    // Resim nesnesi BGR kabul etmiyor; siyah beyaz yazıda kanal sırası önemsiz.
    let mut rgb = Pixmap::new_with_w_h(
        &mupdf::Colorspace::device_rgb(),
        pixmap.width() as i32,
        pixmap.height() as i32,
        false,
    )
    .unwrap();
    rgb.samples_mut().copy_from_slice(pixmap.samples());
    let image = doc
        .add_image(&mupdf::Image::from_pixmap(&rgb).unwrap())
        .unwrap();
    let mut images = doc.new_dict().unwrap();
    images.dict_put("Scan", image).unwrap();
    let mut resources = doc.new_dict().unwrap();
    resources.dict_put("XObject", images).unwrap();
    // Yazı sayfada aşağıdan yukarı: 90 derece yan taranmış belge.
    let stream = doc
        .add_stream(
            &mupdf::Buffer::from_bytes(b"q 0 420 -110 0 110 0 cm /Scan Do Q").unwrap(),
            None,
            false,
        )
        .unwrap();
    let mut object = page.object();
    object.dict_put("Resources", resources).unwrap();
    object.dict_put("Contents", stream).unwrap();
    let path = std::env::temp_dir().join(format!("yadatas-ocr-yan-{}.pdf", std::process::id()));
    doc.save(path.to_str().unwrap()).unwrap();

    let worker = DocWorker::spawn(path.clone(), None).unwrap();
    let mut pages = worker.pages().unwrap();
    pages[0].rotation = 90;
    worker.apply(pages).unwrap();
    let outcome = worker.run_ocr(&*turkish(), Arc::default(), |_| {}).unwrap();
    let hits = worker.search("İğne", 0, 1, 10).unwrap();
    drop(worker);
    std::fs::remove_file(path).unwrap();
    assert_eq!((outcome.recognized, outcome.failed), (1, 0));
    assert_eq!(hits.len(), 1);
}
