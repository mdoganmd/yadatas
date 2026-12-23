use crate::fonts::{
    nearest_standard_with_match, normalize_pdf_name, resolve_original, strip_subset_prefix,
    FontRefusal,
};
use crate::render::marks_draw::{correction_layout, Face};
use crate::text::rotate_rect;
use crate::workspace::{rotated, Workspace};
use crate::{
    CoreError, Document, EditRefusal, FontName, Mark, PageRef, PointPt, QuadPt, RectPt, Rgb, SizePt,
};
use mupdf::pdf::PdfPage;
use mupdf::text_page::{TextCharFlags, TextLine};
use mupdf::{Point, Rect, TextPageFlags, WriteMode};
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub struct LineInfo {
    pub rect: RectPt,
    pub baseline: f32,
    pub text: String,
    pub size: f32,
    pub color: Rgb,
    pub bold: bool,
    pub italic: bool,
    pub font: String,
    pub nearest: FontName,
    pub original: Option<String>,
    pub font_warning: Option<FontRefusal>,
    pub correction_font: Option<CorrectionFont>,
    pub status: LineStatus,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CorrectionFont {
    pub name: String,
    pub nearest: FontName,
    pub refusals: [Option<FontRefusal>; 4],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LineStatus {
    Editable,
    Skewed,
    Unreadable,
    SizeOutOfRange,
    ComplexScript,
    ClipText,
    InField,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EditLines {
    pub lines: Vec<LineInfo>,
    pub scanned: bool,
}

#[derive(Clone)]
pub struct LineEdit {
    pub line: RectPt,
    pub text: String,
    pub font: FontName,
    pub original: Option<String>,
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub color: Rgb,
}

impl LineEdit {
    pub(crate) fn unchanged(&self, line: &LineInfo) -> bool {
        self.text == line.text
            && self.font == line.nearest
            && self.original == line.original
            && self.size == line.size
            && self.bold == line.bold
            && self.italic == line.italic
            && self.color == line.color
    }

    pub(crate) fn into_mark(self, rect: RectPt) -> Mark {
        Mark::TextBox {
            rect,
            text: self.text,
            font: self.font,
            original: self.original,
            size: self.size,
            bold: self.bold,
            italic: self.italic,
            color: self.color,
            upright: 0,
            bake: true,
        }
    }
}

impl LineStatus {
    pub(crate) fn check(self) -> Result<(), CoreError> {
        Err(CoreError::EditRefused(match self {
            Self::Editable => return Ok(()),
            Self::Skewed => EditRefusal::Skewed,
            Self::Unreadable => EditRefusal::Unreadable,
            Self::SizeOutOfRange => EditRefusal::SizeOutOfRange,
            Self::ComplexScript => EditRefusal::ComplexScript,
            Self::ClipText => EditRefusal::ClipText,
            Self::InField => EditRefusal::InField,
        }))
    }
}

pub(crate) enum CorrectionAnchor<'a> {
    Baseline(f32),
    Update(&'a Mark),
}

impl Workspace {
    pub(crate) fn prepare_correction_box(
        &self,
        page: PageRef,
        mark: &mut Mark,
        previous_text: &str,
        anchor: CorrectionAnchor<'_>,
        grow: bool,
    ) -> Result<bool, CoreError> {
        let refuse = CoreError::EditRefused;
        if matches!(mark, Mark::TextBox { size, .. } if !(4. ..=144.).contains(size)) {
            return Err(refuse(EditRefusal::SizeOutOfRange));
        }
        mark.validate()?;
        let Mark::TextBox {
            rect,
            text,
            font,
            original,
            size,
            bold,
            italic,
            upright,
            ..
        } = mark
        else {
            return Err(CoreError::InvalidMark);
        };
        if text.trim().is_empty() {
            return Ok(false);
        }
        if text.chars().any(mupdf::text_page::is_complex_script_char) {
            return Err(refuse(EditRefusal::ComplexScript));
        }

        let (frame, _) = self.frame(page)?;
        let view = rotated(frame, *upright);
        let mut placed = rotate_rect(*rect, frame, *upright);
        let available = view.width - placed.x;
        let width = if grow { available } else { placed.w };
        let mut faces = self.fonts.borrow_mut();
        let (layout, ascent, height) = correction_layout(
            &mut faces,
            text,
            Face(*font, *bold, *italic),
            original.as_deref(),
            *size,
            width.max(0.),
        )
        .map_err(internal)?;
        if layout.missing {
            return Err(refuse(EditRefusal::MissingGlyph));
        }
        let mut required: f32 = 0.;
        let mut rightmost: f32 = 0.;
        for line in &layout.lines {
            let mut x = 0.;
            for glyph in line {
                if !glyph.space {
                    rightmost = rightmost.max(x + glyph.advance / 2.);
                    required = required.max(x + glyph.advance);
                }
                x += glyph.advance;
            }
        }
        if grow {
            // Yuvarlama yüzünden sınırdaki son harf sonraki satıra düşmesin.
            placed.w = if layout.lines.len() > text.split('\n').count() {
                available
            } else {
                placed.w.max(required + 0.01).min(available)
            };
        }
        match anchor {
            CorrectionAnchor::Baseline(baseline) => {
                placed.y = baseline - ascent;
                placed.h = height;
            }
            CorrectionAnchor::Update(Mark::TextBox { font, original, size, bold, italic, .. }) => {
                let old_ascent = faces
                    .text_box_ascent(Face(*font, *bold, *italic), original.as_deref(), *size)
                    .map_err(internal)?;
                placed.y += old_ascent - ascent;
                placed.h = placed.h.max(height);
            }
            CorrectionAnchor::Update(_) => return Err(CoreError::InvalidMark),
        }
        if placed.x < 0.
            || placed.y < 0.
            || placed.w <= 0.
            || placed.w > available
            || rightmost > placed.w
            || placed.y + placed.h > view.height
        {
            return Err(refuse(EditRefusal::NoRoom));
        }
        *rect = rotate_rect(placed, view, (360 - *upright) % 360);
        if let Some(record) = self
            .applied
            .iter()
            .find(|a| a.page == (page.source, page.page))
        {
            if record.rects.iter().chain(&record.text_only_rects).any(|r| {
                rect.x <= r.x + r.w
                    && rect.x + rect.w >= r.x
                    && rect.y <= r.y + r.h
                    && rect.y + rect.h >= r.y
            }) {
                return Err(refuse(EditRefusal::RedactedArea));
            }
            if record.left.iter().any(|(needle, _)| {
                crate::redact_verify::increases_occurrences(previous_text, text, needle)
            }) {
                return Err(refuse(EditRefusal::RedactedString));
            }
        }
        mark.validate()?;
        Ok(true)
    }
}

#[derive(PartialEq)]
struct Style {
    name: String,
    size: f32,
    color: Rgb,
    bold: bool,
    italic: bool,
    serif: bool,
    mono: bool,
}

type FontResults = HashMap<(String, bool, bool), Option<FontRefusal>>;

fn internal(_: mupdf::Error) -> CoreError {
    CoreError::Internal("edit line operation failed".into())
}

fn contains(outer: RectPt, inner: RectPt) -> bool {
    outer.x <= inner.x
        && outer.y <= inner.y
        && outer.x + outer.w >= inner.x + inner.w
        && outer.y + outer.h >= inner.y + inner.h
}

struct Frame {
    bounds: Rect,
    size: SizePt,
    rotation: u16,
    source_rotation: u16,
}

impl Frame {
    fn rect(&self, r: Rect) -> RectPt {
        rotate_rect(
            RectPt {
                x: r.x0 - self.bounds.x0,
                y: r.y0 - self.bounds.y0,
                w: r.x1 - r.x0,
                h: r.y1 - r.y0,
            },
            self.size,
            self.rotation,
        )
    }

    fn baseline(&self, origin: Point) -> f32 {
        let p = self.rect(Rect::new(origin.x, origin.y, origin.x, origin.y));
        if (self.source_rotation + self.rotation) % 180 == 90 {
            p.x
        } else {
            p.y
        }
    }

    fn skewed(&self, line: &TextLine<'_>) -> bool {
        let Point { x, y } = line.direction();
        let (along, across) = match self.source_rotation {
            90 => (y, -x),
            180 => (-x, -y),
            270 => (-y, x),
            _ => (x, y),
        };
        line.wmode() != WriteMode::Horizontal
            || along <= 0.
            || across.abs() > along * 2.0_f32.to_radians().tan()
    }
}

impl Document {
    pub(crate) fn edit_lines(
        &self,
        index: u32,
        size: SizePt,
        rotation: u16,
    ) -> Result<EditLines, CoreError> {
        let (frame, text) = line_text(self, index, size, rotation)?;
        let fields: Vec<_> = crate::fields_read::read_page(self, index)?
            .fields
            .into_iter()
            .map(|field| rotate_rect(field.rect, size, rotation))
            .collect();
        let mut fonts = FontResults::new();
        let mut lines = Vec::new();
        for block in text.blocks() {
            lines.extend(
                block
                    .lines()
                    .filter_map(|line| read_line(&frame, &line, &fields, &mut fonts)),
            );
        }
        Ok(EditLines {
            scanned: lines.is_empty(),
            lines,
        })
    }
}

fn read_line(
    frame: &Frame,
    line: &TextLine<'_>,
    fields: &[RectPt],
    fonts: &mut FontResults,
) -> Option<LineInfo> {
    let mut rect: Option<Rect> = None;
    let mut text = String::new();
    let mut origins = Vec::new();
    let mut styles: Vec<(Style, usize)> = Vec::new();
    let clipped = line
        .chars()
        .any(|ch| ch.flags().contains(TextCharFlags::CLIPPED));
    let clip_only = clipped && !line.chars().any(|ch| visible(ch.flags(), ch.argb()));
    let mut unreadable = false;
    let mut complex = false;
    for ch in line.chars() {
        let flags = ch.flags();
        let painted = visible(flags, ch.argb());
        let clips = flags.contains(TextCharFlags::CLIPPED);
        if !painted && !clips {
            continue;
        }
        let quad = Rect::from(ch.quad());
        rect = Some(rect.map_or(quad, |bounds| bounds.r#union(&quad)));
        if painted {
            let c = ch.char().filter(|&c| c != '\0').unwrap_or('\u{fffd}');
            // shortcut: only U+FFFD marks Unreadable; codes MuPDF drops without a glyph are undetectable, upgrade if the wrapper exposes them.
            unreadable |= c == '\u{fffd}';
            complex |= mupdf::text_page::is_complex_script_char(c);
            text.push(c);
        }
        if (!painted && !clip_only) || flags.contains(TextCharFlags::SYNTHETIC) {
            continue;
        }
        origins.push(frame.baseline(ch.origin()));
        let font = ch.font();
        let name = font.as_ref().map(mupdf::Font::name).unwrap_or_default();
        let (_, name_bold, name_italic) = normalize_pdf_name(&name);
        let (r, g, b) = (
            (ch.argb() >> 16) as u8,
            (ch.argb() >> 8) as u8,
            ch.argb() as u8,
        );
        let style = Style {
            name: strip_subset_prefix(&name).to_owned(),
            size: ch.size(),
            color: Rgb(r, g, b),
            bold: name_bold
                || flags.contains(TextCharFlags::BOLD)
                || font.as_ref().is_some_and(mupdf::Font::is_bold),
            italic: name_italic || font.as_ref().is_some_and(mupdf::Font::is_italic),
            serif: font.as_ref().is_some_and(mupdf::Font::is_serif),
            mono: font.as_ref().is_some_and(mupdf::Font::is_monospaced),
        };
        if let Some((_, count)) = styles.iter_mut().find(|(candidate, _)| *candidate == style) {
            *count += 1;
        } else {
            styles.push((style, 1));
        }
    }
    // Yalnız kırpma için kullanılan harfler metne girmez, ancak alanları düzenlemeyi engeller.
    let (style, _) = styles.into_iter().rev().max_by_key(|(_, count)| *count)?;
    let rect = frame.rect(rect?);
    origins.sort_unstable_by(f32::total_cmp);
    let baseline = origins[(origins.len() - 1) / 2];
    let status = if clipped {
        LineStatus::ClipText
    } else if fields.iter().any(|&field| contains(field, rect)) {
        LineStatus::InField
    } else if unreadable {
        LineStatus::Unreadable
    } else if complex {
        LineStatus::ComplexScript
    } else if frame.skewed(line) {
        LineStatus::Skewed
    } else if !(4. ..=144.).contains(&style.size) {
        LineStatus::SizeOutOfRange
    } else {
        LineStatus::Editable
    };
    let (nearest, mapped) = nearest_standard_with_match(&style.name, style.serif, style.mono);
    let mut refusal = |bold, italic| *fonts
        .entry((style.name.clone(), bold, italic))
        .or_insert_with(|| resolve_original(&style.name, bold, italic).err());
    let font_warning = if mapped { None } else { refusal(style.bold, style.italic) };
    let original = (!mapped && font_warning.is_none()).then(|| style.name.clone());
    let correction_font = (!mapped && status == LineStatus::Editable).then(|| CorrectionFont {
        name: style.name.clone(),
        nearest,
        refusals: [refusal(false, false), refusal(true, false), refusal(false, true), refusal(true, true)],
    });
    Some(LineInfo {
        rect,
        baseline,
        text,
        size: style.size,
        color: style.color,
        bold: style.bold,
        italic: style.italic,
        nearest,
        original,
        font_warning,
        correction_font,
        font: style.name,
        status,
    })
}

pub(crate) fn visible(flags: TextCharFlags, argb: u32) -> bool {
    flags.intersects(TextCharFlags::FILLED | TextCharFlags::STROKED) && argb >> 24 != 0
}

pub(crate) fn correction_erase_area(
    doc: &Document,
    page: PageRef,
    size: SizePt,
    line_rect: RectPt,
) -> Result<(Rect, Vec<(char, QuadPt)>), CoreError> {
    let (frame, text) = line_text(doc, page.page, size, page.rotation)?;
    let mut area: Option<Rect> = None;
    let mut neighbours = Vec::new();
    let mut clipped = Vec::new();
    for block in text.blocks() {
        for line in block.lines() {
            let rect = line
                .chars()
                .filter(|ch| {
                    visible(ch.flags(), ch.argb()) || ch.flags().contains(TextCharFlags::CLIPPED)
                })
                .map(|ch| Rect::from(ch.quad()))
                .reduce(|a, b| a.r#union(&b));
            let selected = rect.is_some_and(|r| frame.rect(r) == line_rect);
            if selected && area.is_some() {
                return Err(CoreError::EditRefused(EditRefusal::NeighbourGlyphs));
            }
            for ch in line
                .chars()
                .filter(|ch| !ch.flags().contains(TextCharFlags::SYNTHETIC))
            {
                if ch.flags().contains(TextCharFlags::CLIPPED) {
                    clipped.push(Rect::from(ch.quad()));
                }
                if selected && visible(ch.flags(), ch.argb()) {
                    let r = Rect::from(ch.quad());
                    let (dx, dy) = ((r.x1 - r.x0) / 10., (r.y1 - r.y0) / 10.);
                    let r = Rect::new(r.x0 + dx, r.y0 + dy, r.x1 - dx, r.y1 - dy);
                    area = Some(area.map_or(r, |a| a.r#union(&r)));
                } else {
                    neighbours.push((ch.char().unwrap_or('\0'), native_quad(ch.quad())));
                }
            }
        }
    }
    let area = area.ok_or(CoreError::EditRefused(EditRefusal::NoText))?;
    if clipped.iter().any(|r| area.intersect(r).is_valid()) {
        return Err(CoreError::EditRefused(EditRefusal::ClipText));
    }
    Ok((area, neighbours))
}

fn line_text(
    doc: &Document,
    index: u32,
    size: SizePt,
    rotation: u16,
) -> Result<(Frame, mupdf::TextPage), CoreError> {
    let pdf = PdfPage::try_from(doc.inner.load_page(index as i32).map_err(internal)?)
        .map_err(internal)?;
    let frame = Frame {
        bounds: pdf.bounds().map_err(internal)?,
        size,
        rotation,
        source_rotation: crate::marks_read::page_rotation(&pdf).map_err(internal)?,
    };
    let text = pdf
        .to_display_list(false)
        .and_then(|list| {
            list.to_text_page(TextPageFlags::IGNORE_ACTUALTEXT | TextPageFlags::COLLECT_STYLES)
        })
        .map_err(internal)?;
    Ok((frame, text))
}

pub(crate) fn native_quad(q: mupdf::Quad) -> QuadPt {
    let point = |p: Point| PointPt { x: p.x, y: p.y };
    QuadPt {
        ul: point(q.ul),
        ur: point(q.ur),
        ll: point(q.ll),
        lr: point(q.lr),
    }
}

pub(crate) fn correction_glyphs(
    doc: &Document,
    page: PageRef,
    size: SizePt,
) -> Result<crate::text::TextLine, CoreError> {
    let (_, text) = line_text(doc, page.page, size, page.rotation)?;
    let mut chars = Vec::new();
    for block in text.blocks() {
        for line in block.lines() {
            chars.extend(
                line.chars()
                    .filter(|ch| !ch.flags().contains(TextCharFlags::SYNTHETIC))
                    .map(|ch| crate::text::TextChar {
                        c: ch.char().unwrap_or('\0'),
                        synthetic: false,
                        quad: native_quad(ch.quad()),
                    }),
            );
        }
    }
    Ok(crate::text::TextLine { chars })
}
