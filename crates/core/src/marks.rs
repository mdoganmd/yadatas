use crate::text::rotate_rect;
use crate::{CoreError, DocInfo, RectPt, SizePt};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MarkId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ImageId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    File { obj: i32 },
    New,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointPt {
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QuadPt {
    pub ul: PointPt,
    pub ur: PointPt,
    pub ll: PointPt,
    pub lr: PointPt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkupKind {
    Highlight,
    Underline,
    StrikeOut,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FontName {
    Arial,
    Calibri,
    TimesNewRoman,
    SegoeUi,
    CourierNew,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Mark {
    TextMarkup {
        kind: MarkupKind,
        quads: Vec<QuadPt>,
        color: Rgb,
    },
    Ink {
        strokes: Vec<Vec<PointPt>>,
        color: Rgb,
        width: f32,
        highlighter: bool,
        /// Form doldur ✓/✗ işareti: boyutlanırken oranı korur. Dosyada açıklama sözlüğünde özel `/PdfAppStamp true` anahtarı olarak durur.
        stamp: bool,
    },
    /// `at`, ikonun Rect'inin döndürülmemiş sol üst köşesidir. Kayıtlı çerçeve: kaynak sayfanın
    /// `/Rotate` uygulanmamış hali, CropBox köşesi başlangıç, y aşağı doğru (PDF kullanıcı uzayı DEĞİL).
    /// Görev 4/5 yazarken bu çerçeveden PDF uzayına (`y' = CropBox üst - y`) ve ikon boyutuna çevirmelidir.
    Note {
        at: PointPt,
        text: String,
        created: String,
    },
    TextBox {
        rect: RectPt,
        text: String,
        font: FontName,
        original: Option<String>,
        bake: bool,
        size: f32,
        bold: bool,
        italic: bool,
        color: Rgb,
        /// Oluşturulduğu görünümün toplam saat yönünde dönüşü (kaynak `/Rotate` + sayfa dönüşü; nesne bu görünümde dik durur,
        /// döndürülmemiş sayfada saat yönünün tersine bu kadar döner). Çekirdek yazar, istemci değeri yok sayılır.
        upright: u16,
    },
    Image {
        rect: RectPt,
        image: ImageId,
        upright: u16,
    },
    Signature {
        rect: RectPt,
        image: ImageId,
        upright: u16,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlacedMark {
    pub id: MarkId,
    pub origin: Origin,
    pub mark: Mark,
    /// Dosyadaki metin kutusunun yazı tipi listemizde yoksa özgün yazı tipi adı (en yakın yazı tipine eşlendi); yalnız okunan açıklamalarda.
    pub font_replaced: Option<String>,
    pub correction_font: Option<Arc<crate::CorrectionFont>>,
    pub view_rotation: u16,
    /// Yalnız görsel/imza: sayfanın kendi içeriğinin arkasına gönderildi (kaydedince içerik akışının başına gömülür).
    pub behind: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum MarkOp {
    Add(Mark),
    Update(MarkId, Mark),
    Delete(MarkId),
    Raise(MarkId),
    Lower(MarkId),
}

/// Ekran koordinatlarında gelen işlem.
pub type MarkOpView = MarkOp;
/// Ekran koordinatlarında döndürülen ekleme.
pub type MarkView = PlacedMark;

#[derive(Clone, Debug, PartialEq)]
pub struct MarksResult {
    pub marks: Vec<MarkView>,
    pub skipped: bool,
}

#[derive(Clone, Debug)]
pub struct ApplyMarkResult {
    pub info: DocInfo,
    pub marks: Vec<MarkView>,
    pub dropped_history: bool,
    /// Görsel sayfanın arkasına gönderildi ama sayfa zemini onu tamamen örtüyor.
    pub behind_hidden: bool,
    pub font_warning: Option<crate::FontRefusal>,
}

pub(crate) type MarkPage = (u32, u32);
pub(crate) type MarkSnapshot = HashMap<MarkPage, Arc<Vec<PlacedMark>>>;
pub(crate) type ImageMap = HashMap<ImageId, Arc<StoredImage>>;

pub(crate) struct StoredImage {
    pub(crate) bytes: Vec<u8>,
    pub(crate) watermark_extent: Option<(i32, i32)>,
    pub(crate) reencode_for_pdf: bool,
}
pub(crate) const NOTE_SIZE: f32 = 20.;

#[derive(Default)]
pub struct MarkStore {
    // Dosya okumaları geçmişten bağımsızdır. Durum yalnız dosyadan ayrılan listeleri tutar.
    pub(crate) file: HashMap<MarkPage, Vec<PlacedMark>>,
    pub(crate) images: ImageMap,
    pub(crate) watermark_preview: std::cell::RefCell<Option<crate::page_info_draw::WatermarkPreview>>,
    pub(crate) loaded: HashSet<MarkPage>,
    pub(crate) skipped: HashSet<MarkPage>,
    /// Çizimde bir ekleme atlandı ya da eklemesiz çizime düşüldü (sayfa başına).
    pub(crate) draw_failed: std::cell::RefCell<HashSet<MarkPage>>,
    pub(crate) rotations: HashMap<MarkPage, u16>,
    pub(crate) unplaced: HashSet<ImageId>,
    next_mark: u64,
    next_image: u64,
}

/// Ekran koordinatlarında kabul edilen en büyük mutlak değer (pt).
const MAX_COORD: f32 = 14_400.;

impl MarkStore {
    pub(crate) fn next_mark(&mut self) -> MarkId {
        self.next_mark += 1;
        MarkId(self.next_mark)
    }

    pub(crate) fn add_image(&mut self, bytes: Vec<u8>, preview: Option<ImageId>) -> Result<(ImageId, SizePt), CoreError> {
        if bytes.len() > 100 * 1024 * 1024 {
            return Err(CoreError::ImageTooLarge);
        }
        let (size, reencode_for_pdf) = crate::image_tools::check_image_embedding(&bytes)?;
        // Aynı anda tek yerleştirme sürer: iptal edilen seçimler bellekte kalmasın.
        for old in self.unplaced.drain() {
            if Some(old) != preview {
                self.images.remove(&old);
            }
        }
        let id = self.store_image(bytes, None, reencode_for_pdf);
        self.unplaced.insert(id);
        Ok((id, size))
    }

    pub(crate) fn store_image(
        &mut self,
        bytes: Vec<u8>,
        watermark_extent: Option<(i32, i32)>,
        reencode_for_pdf: bool,
    ) -> ImageId {
        self.next_image += 1;
        let id = ImageId(self.next_image);
        self.images.insert(id, Arc::new(StoredImage { bytes, watermark_extent, reencode_for_pdf }));
        id
    }
}

impl Mark {
    pub(crate) fn same_variant(&self, other: &Mark) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }

    /// Ekran koordinatlarında gelen ekleme verisini denetler.
    pub(crate) fn validate(&self) -> Result<(), CoreError> {
        let ok = |v: f32| v.is_finite() && v.abs() <= MAX_COORD;
        let point = |p: &PointPt| ok(p.x) && ok(p.y);
        let rect = |r: &RectPt| [r.x, r.y, r.w, r.h].into_iter().all(ok) && r.w > 0. && r.h > 0.;
        let valid = match self {
            Self::TextMarkup { quads, .. } => {
                !quads.is_empty() && quads.iter().all(|q| [&q.ul, &q.ur, &q.ll, &q.lr].into_iter().all(point))
            }
            Self::Ink { strokes, width, .. } => {
                !strokes.is_empty()
                    && strokes.len() <= 1_000
                    && strokes.iter().all(|s| !s.is_empty() && s.len() <= 10_000 && s.iter().all(point))
                    && (0.25..=50.).contains(width)
            }
            Self::Note { at, text, .. } => point(at) && text.chars().count() <= 10_000,
            Self::TextBox { rect: r, size, text, original, .. } => {
                rect(r)
                    && (4.0..=144.).contains(size)
                    && text.chars().take(10_001).count() <= 10_000
                    && original.as_ref().is_none_or(|name| {
                        name.chars().take(65).count() <= 64 && !name.chars().any(char::is_control)
                    })
            }
            Self::Image { rect: r, .. } | Self::Signature { rect: r, .. } => rect(r),
        };
        if valid {
            Ok(())
        } else {
            Err(CoreError::InvalidMark)
        }
    }

    pub(crate) fn upright(&self) -> Option<u16> {
        match self {
            Self::TextBox { upright, .. } | Self::Image { upright, .. } | Self::Signature { upright, .. } => Some(*upright),
            _ => None,
        }
    }

    pub(crate) fn set_upright(&mut self, value: u16) {
        if let Self::TextBox { upright, .. } | Self::Image { upright, .. } | Self::Signature { upright, .. } = self {
            *upright = value;
        }
    }

    pub(crate) fn image(&self) -> Option<ImageId> {
        match self {
            Self::Image { image, .. } | Self::Signature { image, .. } => Some(*image),
            _ => None,
        }
    }

    pub(crate) fn rotate(&mut self, size: SizePt, rotation: u16) {
        if rotation == 0 {
            return;
        }
        let point = |p: &mut PointPt| {
            let r = rotate_rect(
                RectPt {
                    x: p.x,
                    y: p.y,
                    w: 0.,
                    h: 0.,
                },
                size,
                rotation,
            );
            *p = PointPt { x: r.x, y: r.y };
        };
        match self {
            Self::TextMarkup { quads, .. } => {
                for q in quads {
                    for p in [&mut q.ul, &mut q.ur, &mut q.ll, &mut q.lr] {
                        point(p);
                    }
                }
            }
            Self::Ink { strokes, .. } => strokes.iter_mut().flatten().for_each(point),
            Self::Note { at, .. } => {
                let r = rotate_rect(
                    RectPt { x: at.x, y: at.y, w: NOTE_SIZE, h: NOTE_SIZE },
                    size,
                    rotation,
                );
                *at = PointPt { x: r.x, y: r.y };
            }
            Self::TextBox { rect, .. }
            | Self::Image { rect, .. }
            | Self::Signature { rect, .. } => {
                *rect = rotate_rect(*rect, size, rotation);
            }
        }
    }
}
