//! Sayfanın altına çizilen doğrulama QR'ı ve UYAP satırı. Girdiler güvenilmeyen dosyadan gelir: yalnız QR modülü ve
//! yazı olurlar; bağlantı eklenmez, hiçbir yere gidilmez.

use super::html::Measure;
use mupdf::{ColorParams, Colorspace, Device, Font, Matrix, Path, Text};
use qrcodegen::{QrCode, QrCodeEcc, QrSegment, Version};

/// Damga varken alt boşluğun en azı (pt).
pub(super) const STAMP_ROOM: f32 = 56.;
const URL: &str = "https://evrakdogrula.uyap.gov.tr/";
const BEFORE: &str = "UYAP Bilişim Sistemindeki bu dokümana http://vatandas.uyap.gov.tr adresinden ";
const AFTER: &str = " ile erişebilirsiniz";
const QR_SIZE: f32 = 30.;
const LINE_X: f32 = 53.;

pub(super) struct Stamp {
    qr: Option<QrCode>,
    web_id: Option<String>,
    text: String,
}

impl Stamp {
    pub(super) fn new(verify_code: Option<&str>, web_id: Option<&str>) -> Option<Stamp> {
        let qr = verify_code
            .filter(|c| (1..=64).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_alphanumeric()))
            .and_then(|c| {
                let segments = QrSegment::make_segments(&format!("{URL}{c}"));
                QrCode::encode_segments_advanced(&segments, QrCodeEcc::Medium, Version::MIN, Version::MAX, None, false).ok()
            });
        // Kod resmi görünüşlü bir cümlenin içine yazılır: adres ya da başka yazı kurulamasın diye harfleri sınırlı.
        let web_id = web_id.filter(|w| (1..=128).contains(&w.len()) && w.bytes().all(|b| b.is_ascii_alphanumeric() || b" -+/=_".contains(&b))).map(str::to_string);
        if qr.is_none() && web_id.is_none() {
            return None;
        }
        let text = web_id.as_ref().map(|w| format!("{BEFORE}{w}{AFTER}")).unwrap_or_default();
        Some(Stamp { qr, web_id, text })
    }

    /// Satırın çizilen metni (eksik metin denetimi için); yalnız QR varsa boş.
    pub(super) fn text(&self) -> &str {
        &self.text
    }

    pub(super) fn draw(&self, device: &Device, page_width: f32, page_height: f32, measure: &mut Measure) -> Result<(), mupdf::Error> {
        let gray = Colorspace::device_gray();
        let fill = |path: &Path| device.fill_path(path, false, &Matrix::IDENTITY, &gray, &[0.], 1., ColorParams::default());
        if let Some(qr) = &self.qr {
            let module = QR_SIZE / qr.size() as f32;
            let (left, top) = (page_width - 29. - QR_SIZE, page_height - 22. - QR_SIZE);
            let mut path = Path::new()?;
            for y in 0..qr.size() {
                for x in (0..qr.size()).filter(|&x| qr.get_module(x, y)) {
                    let (x0, y0) = (left + x as f32 * module, top + y as f32 * module);
                    path.rect(x0, y0, x0 + module, y0 + module)?;
                }
            }
            fill(&path)?;
        }
        let Some(web_id) = &self.web_id else { return Ok(()) };
        let end = page_width - 67.;
        let mut line = Path::new()?;
        line.rect(LINE_X, page_height - 34.4, end, page_height - 33.6)?;
        fill(&line)?;

        let code_width = measure.mono().map(|f| advance(f, web_id, 8.)).transpose()?.unwrap_or(0.);
        let width = |measure: &mut Measure, text| measure.width(text, 7., false, false, false);
        let total = width(measure, BEFORE) + code_width + width(measure, AFTER);
        // Uzun kod QR'a değmesin: bütün boyutlar aynı oranda küçülür.
        let scale = ((end - LINE_X) / total).min(1.);
        let mut text = Text::new()?;
        let mut x = LINE_X;
        for (part, mono) in [(BEFORE, false), (web_id.as_str(), true), (AFTER, false)] {
            let size = if mono { 8. } else { 7. } * scale;
            let Some(font) = (if mono { measure.mono() } else { measure.font(false, false, false) }) else { continue };
            text.show_string(font, &Matrix::new(size, 0., 0., -size, x, page_height - 24.), part)?;
            x += advance(font, part, size)?;
        }
        device.fill_text(&text, &Matrix::IDENTITY, &gray, &[0.], 1., ColorParams::default())
    }
}

fn advance(font: &Font, text: &str, size: f32) -> Result<f32, mupdf::Error> {
    text.chars().try_fold(0., |sum, c| Ok(sum + font.advance_glyph(font.encode_character(c as i32)?)? * size))
}
