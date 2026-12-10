use crate::{CoreError, FontName, ImageId, SizePt};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

pub(crate) const MARGIN_PT: f32 = 34.;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PageUid(pub u64);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "pages", rename_all = "camelCase")]
pub enum Scope {
    All,
    Pages(Vec<PageUid>),
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Placement {
    Front,
    Back,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Keep {
    Removable,
    Baked,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextStyle {
    pub font: FontName,
    pub size_pt: f32,
    pub color: [u8; 3],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum WatermarkContent {
    Text {
        text: String,
        style: TextStyle,
        opacity: f32,
        // Ekran koordinatlarında pozitif açı saat yönündedir.
        angle_deg: f32,
    },
    Image {
        image: ImageId,
        scale: f32,
        opacity: f32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "index", rename_all = "camelCase")]
pub enum Anchor {
    Grid(u8),
    Diagonal,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Watermark {
    pub content: WatermarkContent,
    pub anchor: Anchor,
    pub placement: Placement,
    pub scope: Scope,
    pub keep: Keep,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum NumberFormat {
    Plain,
    OfTotal,
    Word { word: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Slot {
    TopLeft,
    TopCenter,
    TopRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

impl Slot {
    pub(crate) fn index(self) -> usize {
        self as usize
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageNumbers {
    pub format: NumberFormat,
    pub slot: Slot,
    pub start: u32,
    pub style: TextStyle,
    pub scope: Scope,
    pub keep: Keep,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeaderFooter {
    pub cells: [String; 6],
    pub style: TextStyle,
    pub date: String,
    pub scope: Scope,
    pub keep: Keep,
}

impl HeaderFooter {
    fn is_blank(&self) -> bool {
        self.cells.iter().all(|text| text.trim().is_empty())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageInfo {
    pub watermark: Option<Watermark>,
    pub numbers: Option<PageNumbers>,
    pub header_footer: Option<HeaderFooter>,
    pub foreign_removal: bool,
}

impl PageInfo {
    pub fn validate(
        &self,
        pages: &[PageUid],
        has_image: impl Fn(ImageId) -> bool,
    ) -> Result<(), CoreError> {
        let valid_text = |s: &str| s.chars().count() <= 500;
        let valid_style = |s: TextStyle| (4. ..=200.).contains(&s.size_pt);
        let valid_opacity = |opacity| (0. ..=1.).contains(&opacity);
        let present: HashSet<_> = pages.iter().copied().collect();
        let valid_scope = |scope: &Scope| match scope {
            Scope::All => true,
            Scope::Pages(ids) => {
                let mut seen = HashSet::new();
                !ids.is_empty()
                    && ids.len() <= pages.len()
                    && ids
                        .iter()
                        .all(|uid| present.contains(uid) && seen.insert(uid))
            }
        };
        if let Some(w) = &self.watermark {
            let valid_content = match &w.content {
                WatermarkContent::Text {
                    text,
                    style,
                    opacity,
                    angle_deg,
                } => {
                    valid_text(text)
                        && valid_style(*style)
                        && valid_opacity(*opacity)
                        && (-360. ..=360.).contains(angle_deg)
                }
                WatermarkContent::Image {
                    image,
                    scale,
                    opacity,
                } => has_image(*image) && (0.05..=10.).contains(scale) && valid_opacity(*opacity),
            };
            if !valid_content || matches!(w.anchor, Anchor::Grid(9..)) || !valid_scope(&w.scope) {
                return Err(CoreError::PageInfoInvalid);
            }
        }
        if let Some(n) = &self.numbers {
            if n.start > 999_999
                || matches!(&n.format, NumberFormat::Word { word } if word.chars().count() > 32)
                || !valid_style(n.style)
                || !valid_scope(&n.scope)
            {
                return Err(CoreError::PageInfoInvalid);
            }
        }
        if let Some(h) = &self.header_footer {
            if !h.cells.iter().all(|s| valid_text(s))
                || h.date.chars().count() > 64
                || !valid_style(h.style)
                || !valid_scope(&h.scope)
            {
                return Err(CoreError::PageInfoInvalid);
            }
            let total = match &h.scope {
                Scope::All => pages.len(),
                Scope::Pages(ids) => ids.len(),
            };
            // Son sıra, sayfa jetonunun en uzun hâlini verir.
            let longest = Count {
                ordinal: total.saturating_sub(1),
                total,
            };
            if h.cells
                .iter()
                .any(|s| header_text(s, &h.date, longest).chars().count() > 2_000)
            {
                return Err(CoreError::PageInfoInvalid);
            }
            if self
                .numbers
                .as_ref()
                .is_some_and(|n| !h.cells[n.slot.index()].trim().is_empty())
            {
                return Err(CoreError::PageInfoSlotConflict);
            }
        }
        Ok(())
    }

    pub(crate) fn retain_pages(&mut self, present: &HashSet<PageUid>) {
        let exhausted = |scope: &mut Scope| match scope {
            Scope::All => false,
            Scope::Pages(ids) => {
                ids.retain(|id| present.contains(id));
                ids.is_empty()
            }
        };
        let _ = self.watermark.take_if(|w| exhausted(&mut w.scope));
        let _ = self.numbers.take_if(|n| exhausted(&mut n.scope));
        let _ = self.header_footer.take_if(|h| exhausted(&mut h.scope));
    }

    pub(crate) fn normalize_blank_header_footer(&mut self) {
        if self.header_footer.as_ref().is_some_and(HeaderFooter::is_blank) {
            self.header_footer = None;
        }
    }

    pub(crate) fn image(&self) -> Option<ImageId> {
        match self.watermark.as_ref()?.content {
            WatermarkContent::Image { image, .. } => Some(image),
            _ => None,
        }
    }

    pub(crate) fn has_overlay(&self) -> bool {
        self.watermark.is_some() || self.numbers.is_some() || self.header_footer.is_some()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Count {
    pub ordinal: usize,
    pub total: usize,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct OnPage {
    pub watermark: bool,
    pub numbers: Option<Count>,
    pub header_footer: Option<Count>,
}

impl OnPage {
    pub fn is_empty(self) -> bool {
        !self.watermark && self.numbers.is_none() && self.header_footer.is_none()
    }
}

enum ScopedOrder {
    All(usize),
    Pages(HashMap<PageUid, usize>),
}

impl ScopedOrder {
    fn new(scope: &Scope, pages: &[PageUid]) -> Self {
        match scope {
            Scope::All => Self::All(pages.len()),
            Scope::Pages(ids) => {
                let covered: HashSet<_> = ids.iter().copied().collect();
                Self::Pages(
                    pages
                        .iter()
                        .filter(|uid| covered.contains(uid))
                        .enumerate()
                        .map(|(i, &uid)| (uid, i))
                        .collect(),
                )
            }
        }
    }

    fn count(&self, index: usize, uid: PageUid) -> Option<Count> {
        match self {
            Self::All(total) => Some(Count {
                ordinal: index,
                total: *total,
            }),
            Self::Pages(positions) => Some(Count {
                ordinal: *positions.get(&uid)?,
                total: positions.len(),
            }),
        }
    }
}

#[derive(Default)]
pub(crate) struct Layout {
    watermark: Option<ScopedOrder>,
    numbers: Option<ScopedOrder>,
    header_footer: Option<ScopedOrder>,
}

impl Layout {
    pub(crate) fn new(info: &PageInfo, pages: &[PageUid]) -> Self {
        Self {
            watermark: info
                .watermark
                .as_ref()
                .map(|w| ScopedOrder::new(&w.scope, pages)),
            numbers: info
                .numbers
                .as_ref()
                .map(|n| ScopedOrder::new(&n.scope, pages)),
            header_footer: info
                .header_footer
                .as_ref()
                .filter(|h| !h.is_blank())
                .map(|h| ScopedOrder::new(&h.scope, pages)),
        }
    }

    pub(crate) fn at(&self, index: usize, uid: PageUid) -> OnPage {
        let count = |scope: &Option<ScopedOrder>| scope.as_ref()?.count(index, uid);
        OnPage {
            watermark: count(&self.watermark).is_some(),
            numbers: count(&self.numbers),
            header_footer: count(&self.header_footer),
        }
    }
}

pub(crate) fn number_text(numbers: &PageNumbers, count: Count) -> String {
    let number = numbers.start as usize + count.ordinal;
    match &numbers.format {
        NumberFormat::Plain => number.to_string(),
        NumberFormat::OfTotal => format!("{number} / {}", count.total),
        NumberFormat::Word { word } => format!("{word} {number}"),
    }
}

pub(crate) fn header_text(text: &str, date: &str, count: Count) -> String {
    text.replace("{page}", &(count.ordinal + 1).to_string())
        .replace("{total}", &count.total.to_string())
        .replace("{date}", date)
}

pub(crate) fn diagonal_angle(size: SizePt) -> f32 {
    size.height.atan2(size.width).to_degrees()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_range_start_counts_from_range() {
        let pages: Vec<_> = (0..12).map(PageUid).collect();
        let mut numbers = PageNumbers {
            format: NumberFormat::Plain,
            slot: Slot::TopLeft,
            start: 1,
            style: TextStyle {
                font: FontName::Arial,
                size_pt: 12.,
                color: [0; 3],
            },
            scope: Scope::Pages(pages[1..10].to_vec()),
            keep: Keep::Removable,
        };
        let order = ScopedOrder::new(&numbers.scope, &pages);
        assert_eq!(order.count(0, pages[0]), None);
        let count = order.count(1, pages[1]).unwrap();
        assert_eq!(number_text(&numbers, count), "1");
        numbers.format = NumberFormat::OfTotal;
        assert_eq!(number_text(&numbers, count), "1 / 9");
        numbers.format = NumberFormat::Word {
            word: "Sayfa".into(),
        };
        assert_eq!(number_text(&numbers, count), "Sayfa 1");
        let mut reordered = pages.clone();
        reordered.swap(1, 2);
        assert_eq!(
            ScopedOrder::new(&numbers.scope, &reordered).count(2, pages[1]),
            Some(Count {
                ordinal: 1,
                total: 9
            })
        );
    }

    #[test]
    fn diagonal_angle_matches_page_diagonal() {
        let portrait = SizePt {
            width: 300.,
            height: 400.,
        };
        let landscape = crate::workspace::rotated(portrait, 90);
        for size in [portrait, landscape] {
            let angle = diagonal_angle(size);
            assert!((angle.to_radians().tan() - size.height / size.width).abs() < 0.00001);
            assert!((0. ..90.).contains(&angle));
        }
        assert!((diagonal_angle(portrait) + diagonal_angle(landscape) - 90.).abs() < 0.00001);
    }
}
