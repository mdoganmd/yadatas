use crate::error::CoreError;
use std::path::Path;

pub fn probe_recovery_pdf(path: &Path) -> Result<bool, CoreError> {
    let corrupt = |_| CoreError::Corrupt;
    let path = path.to_str().ok_or(CoreError::Corrupt)?;
    let pdf = mupdf::pdf::PdfDocument::open(path).map_err(corrupt)?;
    let encrypted = pdf.needs_password().map_err(corrupt)?;
    if !encrypted && pdf.page_count().map_err(corrupt)? <= 0 {
        return Err(CoreError::Corrupt);
    }
    Ok(encrypted)
}

/// Punto; sayfa döndürmesi uygulanmış.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SizePt {
    pub width: f32,
    pub height: f32,
}

/// MuPDF belgesi; `Send` değildir.
pub struct Document {
    pub(crate) inner: mupdf::Document,
    pub(crate) pages: u32,
}

impl Document {
    pub fn open(path: &Path, password: Option<&str>) -> Result<Document, CoreError> {
        Self::open_with_password_requirement(path, password).map(|(doc, _)| doc)
    }

    pub(crate) fn open_with_password_requirement(path: &Path, password: Option<&str>) -> Result<(Document, bool), CoreError> {
        if !path.is_file() {
            return Err(CoreError::NotFound);
        }
        // Paylaşım ihlali ve erişim reddi MuPDF'ten önce yakalanır; yoksa "bozuk" görünür.
        if let Err(e) = std::fs::File::open(path) {
            if matches!(e.raw_os_error(), Some(32 | 33 | 5)) {
                return Err(CoreError::Locked);
            }
        }
        // Windows'ta MuPDF yolu UTF-8 ister.
        let utf8 = path.to_str().ok_or_else(|| CoreError::Internal("path is not valid UTF-8".into()))?;
        Self::finish(mupdf::Document::open(utf8).map_err(|_| CoreError::Corrupt)?, password)
    }

    /// Bellekteki baytlardan açar (üzerine yazılmış dosyanın yedeği); diske dokunmaz.
    pub fn open_bytes(bytes: &[u8], password: Option<&str>) -> Result<Document, CoreError> {
        Self::open_bytes_with_password_requirement(bytes, password).map(|(doc, _)| doc)
    }

    pub(crate) fn open_bytes_with_password_requirement(bytes: &[u8], password: Option<&str>) -> Result<(Document, bool), CoreError> {
        Self::finish(mupdf::Document::from_bytes(bytes, "application/pdf").map_err(|_| CoreError::Corrupt)?, password)
    }

    pub(crate) fn open_shared(bytes: std::sync::Arc<Vec<u8>>, password: Option<&str>) -> Result<Document, CoreError> {
        let pdf = mupdf::pdf::PdfDocument::from_shared_bytes(bytes).map_err(|_| CoreError::Corrupt)?;
        Self::finish((*pdf).clone(), password).map(|(doc, _)| doc)
    }

    fn finish(mut inner: mupdf::Document, password: Option<&str>) -> Result<(Document, bool), CoreError> {
        let needs_password = inner.needs_password().map_err(|_| CoreError::Corrupt)?;
        if needs_password {
            let pw = password.ok_or(CoreError::NeedsPassword)?;
            let ok = inner
                .authenticate(pw)
                .map_err(|_| CoreError::Internal("authenticate failed".into()))?;
            if !ok {
                return Err(CoreError::WrongPassword);
            }
        }
        let pages = inner
            .page_count()
            .map_err(|_| CoreError::Corrupt)?
            .try_into()
            .map_err(|_| CoreError::Corrupt)?;
        Ok((Document { inner, pages }, needs_password))
    }

    pub fn page_count(&self) -> u32 {
        self.pages
    }

    /// Yer imi (outline) girdilerinin toplamı, alt düzeyler dahil.
    pub fn outline_count(&self) -> usize {
        fn n(items: &[mupdf::Outline]) -> usize {
            items.iter().map(|o| 1 + n(&o.down)).sum()
        }
        n(&self.inner.outlines().unwrap_or_default())
    }

    pub fn page_size(&self, index: u32) -> Result<SizePt, CoreError> {
        if index >= self.pages {
            return Err(CoreError::PageOutOfRange);
        }
        let b = self
            .inner
            .load_page(index as i32)
            .and_then(|p| p.bounds())
            .map_err(|_| CoreError::Internal("page load failed".into()))?;
        Ok(SizePt { width: b.x1 - b.x0, height: b.y1 - b.y0 })
    }
}
