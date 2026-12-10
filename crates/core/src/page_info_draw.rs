use crate::marks::{ImageId, MarkStore};
use crate::page_info::{
    diagonal_angle, header_text, number_text, Anchor, OnPage, PageInfo, Placement, TextStyle,
    WatermarkContent, MARGIN_PT,
};
use crate::render::marks_draw::{self, Face, FontFaces};
use crate::SizePt;
use mupdf::{ColorParams, Colorspace, Device, DisplayList, Error, Image, Matrix, Rect};

fn axis(part: usize, start: f32, end: f32, span: f32, margin: f32) -> f32 {
    match part {
        0 => start + margin,
        1 => (start + end - span) / 2.,
        _ => end - margin - span,
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Position {
    pub(crate) column: usize,
    pub(crate) row: usize,
    pub(crate) angle_deg: f32,
}

pub(crate) fn glyph_positions(
    bounds: Rect,
    faces: &mut FontFaces,
    content: &str,
    style: TextStyle,
    position: Position,
    mut place: impl FnMut(Face, &marks_draw::Glyph, Matrix, &mupdf::Font) -> Result<(), Error>,
) -> Result<bool, Error> {
    let (primary_face, fallback_face) = faces.resolve(Face(style.font, false, false))?;
    let (primary, fallback) = (primary_face, fallback_face);
    let primary = faces.font(primary)?;
    let fallback = fallback.map(|face| faces.font(face)).transpose()?;
    let layout = marks_draw::layout(content, primary, fallback, style.size_pt, f32::INFINITY)?;
    let width = |line: &[marks_draw::Glyph]| line.iter().map(|glyph| glyph.advance).sum::<f32>();
    let ascent = primary.ascender() * style.size_pt;
    let line_height = (primary.ascender() - primary.descender()) * style.size_pt;
    let height = layout.lines.len() as f32 * line_height;
    let (sin, cos) = position.angle_deg.to_radians().sin_cos();
    for (row, line) in layout.lines.iter().enumerate() {
        let width = width(line);
        let x = axis(position.column, bounds.x0, bounds.x1, width, MARGIN_PT);
        let y = axis(position.row, bounds.y0, bounds.y1, height, MARGIN_PT);
        let pivot = (x + width / 2., y + height / 2.);
        let mut dx = -width / 2.;
        let dy = ascent + row as f32 * line_height - height / 2.;
        for glyph in line {
            let font = if glyph.fallback {
                fallback.unwrap_or(primary)
            } else {
                primary
            };
            {
                let matrix = Matrix::new(
                    cos * style.size_pt,
                    sin * style.size_pt,
                    sin * style.size_pt,
                    -cos * style.size_pt,
                    pivot.0 + cos * dx - sin * dy,
                    pivot.1 + sin * dx + cos * dy,
                );
                let face = if glyph.fallback {
                    fallback_face.unwrap_or(primary_face)
                } else {
                    primary_face
                };
                place(face, glyph, matrix, font)?;
            }
            dx += glyph.advance;
        }
    }
    Ok(layout.missing || primary_face.0 != style.font)
}

fn draw_text(
    device: &Device,
    bounds: Rect,
    faces: &mut FontFaces,
    content: &str,
    style: TextStyle,
    opacity: f32,
    position: Position,
) -> Result<(), Error> {
    if content.is_empty() || opacity == 0. {
        return Ok(());
    }
    let color = style.color.map(|channel| f32::from(channel) / 255.);
    let cs = Colorspace::device_rgb();
    glyph_positions(
        bounds,
        faces,
        content,
        style,
        position,
        |_, glyph, matrix, font| {
            if !glyph.space {
                if let Some(path) = font.outline_glyph(glyph.code)? {
                    device.fill_path(
                        &path,
                        false,
                        &matrix,
                        &cs,
                        &color,
                        opacity,
                        ColorParams::default(),
                    )?;
                }
            }
            Ok(())
        },
    )?;
    Ok(())
}

pub(crate) fn watermark_position(bounds: Rect, anchor: Anchor, angle: f32) -> Position {
    let (column, row, angle_deg) = match anchor {
        Anchor::Grid(i) => (i as usize % 3, i as usize / 3, angle),
        Anchor::Diagonal => (
            1,
            1,
            -diagonal_angle(SizePt {
                width: bounds.width(),
                height: bounds.height(),
            }),
        ),
    };
    Position {
        column,
        row,
        angle_deg,
    }
}

pub(crate) fn slot_position(i: usize) -> Position {
    Position {
        column: i % 3,
        row: 2 * (i / 3),
        angle_deg: 0.,
    }
}

pub(crate) fn image_matrix(
    bounds: Rect,
    image: &Image,
    extent: Option<(i32, i32)>,
    scale: f32,
    anchor: Anchor,
) -> Matrix {
    image_matrix_at(
        bounds,
        extent.unwrap_or((image.width() as i32, image.height() as i32)),
        crate::image_tools::image_exif_orientation(image),
        scale,
        anchor,
    )
}

fn image_matrix_at(
    bounds: Rect,
    (width, height): (i32, i32),
    exif: u8,
    scale: f32,
    anchor: Anchor,
) -> Matrix {
    let Position {
        column,
        row,
        angle_deg,
    } = watermark_position(bounds, anchor, 0.);
    let raw_w = width as f32 * scale;
    let raw_h = height as f32 * scale;
    let (w, h) = if exif >= 5 {
        (raw_h, raw_w)
    } else {
        (raw_w, raw_h)
    };
    let x = axis(column, bounds.x0, bounds.x1, w, MARGIN_PT);
    let y = axis(row, bounds.y0, bounds.y1, h, MARGIN_PT);
    // 2A'nın EXIF matrisi PDF koordinatlarında, liste ise yukarıdan aşağıya.
    let [a, b, c, d, e, f] = crate::image_tools::orient_matrix(exif, raw_w, raw_h);
    let mut matrix = Matrix::new(raw_w, 0., 0., -raw_h, 0., raw_h);
    matrix.concat(Matrix::new(a, b, c, d, e, f));
    matrix.concat(Matrix::new(1., 0., 0., -1., x, y + h));
    if anchor == Anchor::Diagonal {
        let center_x = x + w / 2.;
        let center_y = y + h / 2.;
        let (sin, cos) = angle_deg.to_radians().sin_cos();
        matrix.concat(Matrix::new(
            cos,
            sin,
            -sin,
            cos,
            center_x - cos * center_x + sin * center_y,
            center_y - sin * center_x - cos * center_y,
        ));
    }
    matrix
}

const WATERMARK_PREVIEW_MAX_PX: u32 = 2048;

// Önbellek belge işçisinde kalır. Havuz yalnız görseli tutan çizim listesini alır.
pub(crate) struct WatermarkPreview {
    pub(crate) id: ImageId,
    image: Image,
    extent: (i32, i32),
    exif: u8,
}

fn draw_watermark(
    device: &Device,
    bounds: Rect,
    watermark: &crate::Watermark,
    store: &MarkStore,
    faces: &mut FontFaces,
    preview: bool,
) -> Result<(), Error> {
    match &watermark.content {
        WatermarkContent::Text {
            text,
            style,
            opacity,
            angle_deg,
        } => draw_text(
            device,
            bounds,
            faces,
            text,
            *style,
            *opacity,
            watermark_position(bounds, watermark.anchor, *angle_deg),
        ),
        WatermarkContent::Image {
            image,
            scale,
            opacity,
        } => {
            if *opacity == 0. {
                return Ok(());
            }
            let stored = store.images
                .get(image)
                .ok_or_else(|| marks_draw::invalid("image unavailable"))?;
            if preview {
                let mut cached = store.watermark_preview.borrow_mut();
                if cached.as_ref().is_none_or(|cached| cached.id != *image) {
                    let original = Image::from_bytes(&stored.bytes)?;
                    let pixels = crate::image_tools::fit(original.to_pixmap()?, WATERMARK_PREVIEW_MAX_PX)
                        .map_err(|_| marks_draw::invalid("invalid watermark image"))?;
                    let mut decoded = Image::from_pixmap(&pixels)?;
                    decoded.set_interpolate(original.interpolate());
                    *cached = Some(WatermarkPreview {
                        id: *image,
                        image: decoded,
                        extent: stored.watermark_extent.unwrap_or((original.width() as i32, original.height() as i32)),
                        exif: crate::image_tools::image_exif_orientation(&original),
                    });
                }
                let cached = cached.as_ref().unwrap();
                let matrix = image_matrix_at(bounds, cached.extent, cached.exif, *scale, watermark.anchor);
                device.fill_image(&cached.image, &matrix, *opacity, ColorParams::default())
            } else {
                let image = Image::from_bytes(&stored.bytes)?;
                let matrix = image_matrix(bounds, &image, stored.watermark_extent, *scale, watermark.anchor);
                device.fill_image(&image, &matrix, *opacity, ColorParams::default())
            }
        }
    }
}

pub(crate) fn compose(
    page: &mupdf::Page,
    rotation: u16,
    overlay: (&PageInfo, OnPage),
    store: &MarkStore,
    faces: &mut FontFaces,
    preview: bool,
) -> Result<(DisplayList, Rect), Error> {
    try_compose(page, rotation, overlay, store, faces, preview).inspect_err(|_| {
        eprintln!("Sayfa bilgisi çizilemedi.");
    })
}

fn try_compose(
    page: &mupdf::Page,
    rotation: u16,
    overlay: (&PageInfo, OnPage),
    store: &MarkStore,
    faces: &mut FontFaces,
    preview: bool,
) -> Result<(DisplayList, Rect), Error> {
    let (info, shown) = overlay;
    let source_bounds = page.bounds()?;
    let ctm = crate::render::rotated_ctm(source_bounds, 1., rotation);
    let bounds = source_bounds.transform(&ctm);
    let mut list = DisplayList::new(bounds)?;
    let device = Device::from_display_list(&mut list)?;
    let watermark = info.watermark.as_ref().filter(|_| shown.watermark);
    let mut failed = 0;
    if let Some(w) = watermark.filter(|w| w.placement == Placement::Back) {
        failed += usize::from(draw_watermark(&device, bounds, w, store, faces, preview).is_err());
    }
    page.run(&device, &ctm)?;
    if let Some(w) = watermark.filter(|w| w.placement == Placement::Front) {
        failed += usize::from(draw_watermark(&device, bounds, w, store, faces, preview).is_err());
    }
    let mut slot = |i: usize, text: &str, style: TextStyle| {
        let position = slot_position(i);
        failed +=
            usize::from(draw_text(&device, bounds, faces, text, style, 1., position).is_err());
    };
    if let (Some(numbers), Some(count)) = (&info.numbers, shown.numbers) {
        slot(
            numbers.slot.index(),
            &number_text(numbers, count),
            numbers.style,
        );
    }
    if let (Some(header), Some(count)) = (&info.header_footer, shown.header_footer) {
        for (i, text) in header
            .cells
            .iter()
            .enumerate()
            .filter(|(_, text)| !text.is_empty())
        {
            slot(i, &header_text(text, &header.date, count), header.style);
        }
    }
    drop(device);
    if failed > 0 {
        eprintln!("Sayfa bilgisi çizilemedi.");
    }
    Ok((list, bounds))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FontName;

    #[test]
    fn header_footer_turkish_glyphs_are_present() {
        let mut faces = FontFaces::default();
        let (primary, _) = faces.resolve(Face(FontName::Arial, false, false)).unwrap();
        let font = faces.font(primary).unwrap();
        let text = "ğışİ";
        let layout = marks_draw::layout(text, font, None, 24., f32::INFINITY).unwrap();
        assert_eq!(layout.lines[0].len(), text.chars().count());
        for (ch, glyph) in text.chars().zip(&layout.lines[0]) {
            assert_ne!(glyph.code, 0, "{ch}");
        }
    }

    #[test]
    fn positive_watermark_angle_is_clockwise() {
        let mut doc = mupdf::pdf::PdfDocument::new();
        doc.new_page((400., 500.)).unwrap();
        let page = doc.load_pdf_page(0).unwrap();
        let info = PageInfo {
            watermark: Some(crate::Watermark {
                content: WatermarkContent::Text {
                    text: "IIIIIIII".into(),
                    style: TextStyle {
                        font: FontName::Arial,
                        size_pt: 36.,
                        color: [0; 3],
                    },
                    opacity: 1.,
                    angle_deg: 30.,
                },
                anchor: Anchor::Grid(4),
                placement: Placement::Front,
                scope: crate::Scope::All,
                keep: crate::Keep::Removable,
            }),
            ..PageInfo::default()
        };
        let shown = OnPage {
            watermark: true,
            ..OnPage::default()
        };
        let (list, _) = compose(
            &page,
            0,
            (&info, shown),
            &MarkStore::default(),
            &mut FontFaces::default(),
            true,
        )
        .unwrap();
        let pixmap = list
            .to_pixmap(&Matrix::IDENTITY, &Colorspace::device_gray(), false)
            .unwrap();
        let width = pixmap.width() as usize;
        let (mut n, mut sum_x, mut sum_y, mut sum_xy) = (0, 0, 0, 0);
        for (i, _) in pixmap
            .samples()
            .iter()
            .enumerate()
            .filter(|(_, s)| **s < 128)
        {
            let (x, y) = ((i % width) as i64, (i / width) as i64);
            n += 1;
            sum_x += x;
            sum_y += y;
            sum_xy += x * y;
        }
        // Glif dizisi ekranda sağa doğru alçalır.
        assert!(n * sum_xy > sum_x * sum_y);
    }
}
