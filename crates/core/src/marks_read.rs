use crate::text::rotate_rect;
use crate::marks::{NOTE_SIZE, FontName, Mark, MarkupKind, PointPt, QuadPt, Rgb};
use crate::{CoreError, Document, RectPt, SizePt};
use mupdf::color::AnnotationColor;
use mupdf::pdf::{PdfAnnotation, PdfAnnotationType as Kind, PdfObject, PdfPage};

type ReadResult<T> = Result<T, mupdf::Error>;

pub(crate) struct FileMarks {
    pub rotation: u16,
    pub marks: Vec<(i32, Mark)>,
    /// FreeText nesne numarası → listede olmayan özgün yazı tipi adı.
    pub replaced: std::collections::HashMap<i32, String>,
    pub skipped: bool,
}

/// Kaynak sayfanın /Rotate değeri (en yakın 90'a yuvarlanmış); ek açıklamaları okumaz.
pub(crate) fn source_rotation(doc: &Document, index: u32) -> Result<u16, CoreError> {
    let page = doc.inner.load_page(index as i32).and_then(PdfPage::try_from).map_err(|_| CoreError::Corrupt)?;
    page_rotation(&page).map_err(|_| CoreError::Corrupt)
}

pub(crate) fn page_rotation(page: &PdfPage) -> ReadResult<u16> {
    let raw = page.rotation()?;
    Ok((((raw.rem_euclid(360) + 45) / 90 * 90) % 360) as u16)
}

pub(crate) fn read(doc: &Document, index: u32, size: SizePt) -> Result<FileMarks, CoreError> {
    let page = doc
        .inner
        .load_page(index as i32)
        .and_then(PdfPage::try_from)
        .map_err(|_| CoreError::Corrupt)?;
    let bounds = page.bounds().map_err(|_| CoreError::Corrupt)?;
    let rotation = page_rotation(&page).map_err(|_| CoreError::Corrupt)?;
    let inverse = (360 - rotation) % 360;
    let mut result = FileMarks {
        rotation,
        marks: Vec::new(),
        replaced: Default::default(),
        skipped: false,
    };
    let mut seen = std::collections::HashSet::new();
    for annot in page.annotations() {
        let Ok(kind) = annot.r#type() else {
            result.skipped = true;
            continue;
        };
        if !supported(kind) {
            continue;
        }
        match read_annot(&page, &annot, kind, bounds, size, inverse) {
            Ok((obj, mut mark)) => {
                // Not ikonunun bağlama noktası read_annot içinde, Rect'in tamamı döndürülerek bulunur.
                if kind != Kind::Text {
                    mark.rotate(size, inverse);
                }
                if seen.insert(obj) {
                    if kind == Kind::FreeText {
                        if let Some(name) = replaced_font(&annot) {
                            result.replaced.insert(obj, name);
                        }
                    }
                    result.marks.push((obj, mark));
                }
            }
            Err(_) => result.skipped = true,
        }
    }
    // MuPDF yükleme sırasında bozuk bir açıklamayı yineleyiciden çıkarabilir.
    match file_objects(&page) {
        Ok((objects, invalid)) => {
            result.skipped |= invalid || objects.iter().any(|(_, obj)| !seen.contains(obj))
        }
        Err(_) => result.skipped = true,
    }
    Ok(result)
}

/// Üretici, desteklenen açıklamaların dizi sırasını korur, ama nesne numaralarını değiştirebilir.
fn file_objects(page: &PdfPage) -> ReadResult<(Vec<(Kind, i32)>, bool)> {
    let Some(annots) = page.object().get_dict("Annots")? else {
        return Ok((Vec::new(), false));
    };
    let mut objects = Vec::new();
    let mut skipped = false;
    for obj in annots.array_iter()? {
        match obj.and_then(|obj| file_object(&obj)) {
            Ok(Some(pair)) => objects.push(pair),
            Ok(None) => {}
            Err(_) => skipped = true,
        }
    }
    Ok((objects, skipped))
}

fn file_object(obj: &PdfObject) -> ReadResult<Option<(Kind, i32)>> {
    let subtype = required(obj, "Subtype")?;
    if !subtype.is_name()? {
        return Err(invalid());
    }
    let kind = match subtype.as_name()?.as_slice() {
        b"Highlight" => Kind::Highlight,
        b"Underline" => Kind::Underline,
        b"StrikeOut" => Kind::StrikeOut,
        b"Ink" => Kind::Ink,
        b"Text" => Kind::Text,
        b"FreeText" => Kind::FreeText,
        _ => return Ok(None),
    };
    Ok(Some((kind, obj.as_indirect()?)))
}

/// `source_objects`, ama okunamayan bir giriş varsa hata verir (Sil'in ekleme taşıması bayat bir sonuca güvenmesin).
pub(crate) fn source_objects_strict(doc: &Document, index: u32) -> ReadResult<Vec<(Kind, i32)>> {
    let (objects, skipped) = file_objects(&PdfPage::try_from(doc.inner.load_page(index as i32)?)?)?;
    if skipped {
        return Err(invalid());
    }
    Ok(objects)
}

pub(crate) fn source_objects(doc: &Document, index: u32) -> ReadResult<Vec<(Kind, i32)>> {
    let (objects, _) = file_objects(&PdfPage::try_from(doc.inner.load_page(index as i32)?)?)?;
    Ok(objects)
}

fn supported(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Highlight
            | Kind::Underline
            | Kind::StrikeOut
            | Kind::Ink
            | Kind::Text
            | Kind::FreeText
    )
}

fn invalid() -> mupdf::Error {
    mupdf::Error::InvalidArgument("invalid annotation".into())
}

fn required(obj: &PdfObject, name: &str) -> ReadResult<PdfObject> {
    obj.get_dict(name)?.ok_or_else(invalid)
}

fn numbers(obj: &PdfObject, stride: usize) -> ReadResult<()> {
    let len = obj.len()?;
    if !obj.is_array()? || len == 0 || len % stride != 0 {
        return Err(invalid());
    }
    for item in obj.array_iter()? {
        let item = item?;
        if !item.is_number()? || !item.as_float()?.is_finite() {
            return Err(invalid());
        }
    }
    Ok(())
}

fn rgb(color: Option<AnnotationColor>) -> Rgb {
    let byte = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
    match color {
        Some(AnnotationColor::Gray(v)) => Rgb(byte(v), byte(v), byte(v)),
        Some(AnnotationColor::Rgb { red, green, blue }) => Rgb(byte(red), byte(green), byte(blue)),
        Some(AnnotationColor::Cmyk {
            cyan,
            magenta,
            yellow,
            key,
        }) => Rgb(
            byte((1. - cyan) * (1. - key)),
            byte((1. - magenta) * (1. - key)),
            byte((1. - yellow) * (1. - key)),
        ),
        None => Rgb(0, 0, 0),
    }
}

/// Dosyanın yazı tipi listemizde yoksa (en yakın yazı tipine eşlendiyse) özgün adı.
fn replaced_font(annot: &PdfAnnotation) -> Option<String> {
    let raw = annot.default_appearance().ok().flatten()?.font_name;
    let family = raw.split_once('+').map_or(raw.as_str(), |(_, family)| family);
    (!font_known(family)).then(|| family.to_owned())
}

fn normalized(name: &str) -> String {
    let name = name.split_once('+').map_or(name, |(_, family)| family);
    name.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect()
}

/// Arial'ın standart karşılıkları (Helvetica ve PDF'in kısa adları) listede sayılır.
fn font_known(name: &str) -> bool {
    let n = normalized(name);
    ["calibri", "times", "segoeui", "courier", "arial", "helvetica", "helv"].iter().any(|p| n.starts_with(p))
        || matches!(n.as_str(), "tiro" | "tibo" | "tiit" | "tibi" | "cour" | "cobo" | "coob" | "cobi" | "hebo" | "heit" | "hebi")
}

fn font_style(name: &str) -> (FontName, bool, bool) {
    let name = normalized(name);
    let font = if name.starts_with("calibri") {
        FontName::Calibri
    } else if name.starts_with("times")
        || matches!(name.as_str(), "tiro" | "tibo" | "tiit" | "tibi")
    {
        FontName::TimesNewRoman
    } else if name.starts_with("segoeui") {
        FontName::SegoeUi
    } else if name.starts_with("courier")
        || matches!(name.as_str(), "cour" | "cobo" | "coob" | "cobi")
    {
        FontName::CourierNew
    } else {
        FontName::Arial
    };
    let bold = name.contains("bold")
        || matches!(
            name.as_str(),
            "hebo" | "hebi" | "tibo" | "tibi" | "cobo" | "cobi"
        );
    let italic = name.contains("italic")
        || name.contains("oblique")
        || matches!(
            name.as_str(),
            "heit" | "hebi" | "tiit" | "tibi" | "coob" | "cobi"
        );
    (font, bold, italic)
}

/// FreeText `/Rotate` (saat yönünün tersine derece), en yakın 90'a.
fn rotate_key(obj: &PdfObject) -> u16 {
    let degrees = obj
        .get_dict("Rotate")
        .ok()
        .flatten()
        .and_then(|v| v.as_int().ok())
        .unwrap_or(0);
    ((degrees.rem_euclid(360) + 45) / 90 * 90 % 360) as u16
}

fn read_annot(
    page: &PdfPage,
    annot: &PdfAnnotation,
    kind: Kind,
    bounds: mupdf::Rect,
    size: SizePt,
    inverse: u16,
) -> ReadResult<(i32, Mark)> {
    let obj = annot.object();
    let xref = annot.xref()?;
    if xref <= 0 {
        return Err(invalid());
    }
    let rect = required(&obj, "Rect")?;
    if rect.len()? != 4 {
        return Err(invalid());
    }
    numbers(&rect, 4)?;
    let point = |p: mupdf::Point| PointPt {
        x: p.x - bounds.x0,
        y: p.y - bounds.y0,
    };
    let rect = || {
        let r = annot.rect()?;
        if ![r.x0, r.x1, r.y0, r.y1].into_iter().all(f32::is_finite) || r.x1 <= r.x0 || r.y1 <= r.y0
        {
            return Err(invalid());
        }
        Ok(RectPt {
            x: r.x0 - bounds.x0,
            y: r.y0 - bounds.y0,
            w: r.x1 - r.x0,
            h: r.y1 - r.y0,
        })
    };
    let text = || -> ReadResult<String> {
        match obj.get_dict("Contents")? {
            Some(text) if !text.is_string()? => Err(invalid()),
            _ => Ok(annot.contents()?.unwrap_or_default().to_owned()),
        }
    };
    let mark = match kind {
        Kind::Highlight | Kind::Underline | Kind::StrikeOut => {
            numbers(&required(&obj, "QuadPoints")?, 8)?;
            let kind = match kind {
                Kind::Highlight => MarkupKind::Highlight,
                Kind::Underline => MarkupKind::Underline,
                _ => MarkupKind::StrikeOut,
            };
            let quads = annot
                .quad_points()?
                .into_iter()
                .map(|q| QuadPt {
                    ul: point(q.ul),
                    ur: point(q.ur),
                    ll: point(q.ll),
                    lr: point(q.lr),
                })
                .collect();
            Mark::TextMarkup {
                kind,
                quads,
                color: rgb(annot.color()?),
            }
        }
        Kind::Ink => {
            let ink = required(&obj, "InkList")?;
            if ink.len()? == 0 {
                return Err(invalid());
            }
            for stroke in ink.array_iter()? {
                numbers(&stroke?, 2)?;
            }
            let strokes = annot
                .ink_list()?
                .into_iter()
                .map(|stroke| stroke.into_iter().map(point).collect())
                .collect();
            Mark::Ink {
                strokes,
                color: rgb(annot.color()?),
                width: annot.border_width()?,
                highlighter: annot.opacity()? < 1.,
                stamp: obj.get_dict("PdfAppStamp")?.is_some_and(|v| v.as_bool().unwrap_or(false)),
            }
        }
        Kind::Text => {
            let created = obj
                .get_dict("CreationDate")?
                .map(|date| date.as_string())
                .transpose()?
                .unwrap_or_default();
            // /NoRotate simge sayfayla dönmez: gösterilen dikdörtgen geri döndürülerek `at` bulunur.
            // `display_rect` kullanıcı uzayında döner; sayfa matrisiyle ekran uzayına çevrilir.
            let shown = annot.display_rect()?.transform(&page.ctm().map_err(|_| invalid())?);
            let shown = RectPt {
                x: shown.x0 - bounds.x0,
                y: shown.y0 - bounds.y0,
                // Simge modeli 20x20'dir; dosyadaki daha büyük/küçük Rect yalnız sol üst köşesiyle anlamlıdır.
                w: NOTE_SIZE,
                h: NOTE_SIZE,
            };
            let RectPt { x, y, .. } = rotate_rect(shown, size, inverse);
            Mark::Note {
                at: PointPt { x, y },
                text: text()?,
                created,
            }
        }
        Kind::FreeText => {
            let appearance = annot.default_appearance()?;
            let (font, bold, italic, size, color) = match appearance {
                Some(a) => {
                    let (font, bold, italic) = font_style(&a.font_name);
                    (font, bold, italic, a.size, rgb(a.color))
                }
                None => (FontName::Arial, false, false, 12., Rgb(0, 0, 0)),
            };
            Mark::TextBox {
                rect: rect()?,
                text: text()?,
                font,
                original: None,
                bake: false,
                size,
                bold,
                italic,
                color,
                upright: rotate_key(&obj),
            }
        }
        _ => return Err(invalid()),
    };
    Ok((xref, mark))
}
