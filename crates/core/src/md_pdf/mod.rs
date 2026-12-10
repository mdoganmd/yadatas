//! Markdown → PDF'in sayfa dizgisi köprüsü: HTML'i MuPDF `fz_story` ile sayfalara döker.
mod batch;
#[cfg(test)]
mod batch_tests;
mod markdown;
#[cfg(test)]
mod markdown_tests;
mod md_io;
#[cfg(test)]
mod md_io_tests;
mod paths;
mod screen;
#[cfg(test)]
mod screen_tests;
mod story;
#[cfg(test)]
mod story_tests;

pub use paths::is_offline;
pub use md_io::{read_md_text, write_md_text, write_md_text_guarded, LineEnding, MdEncoding, MdText};
pub use screen::{markdown_screen, md_image_bytes, resolve_md_link, MdHeading, MdImage, MdScreen};
pub use batch::{convert_markdown, markdown_text_to_pdf, MdFileOutcome, MdProgress, MdResult};
pub use story::{render_html, RenderStats, StoryImages};
pub(crate) use story::{build_archive, render_story, windows_fonts_dir, Geometry, LoadedFont, StorySpec};
#[cfg(test)]
pub(crate) use story::render_html_in;
/// Yalnız testlerde: dışa aktarılan Markdown'un resim bağlantılarını içe aktarıcıyla çözmek için.
#[cfg(test)]
pub(crate) use markdown::markdown_to_html;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Paper {
    #[default]
    A4,
    Letter,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Margin {
    Narrow,
    #[default]
    Normal,
    Wide,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FontSize {
    Small,
    #[default]
    Normal,
    Large,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PageSetup {
    pub paper: Paper,
    pub margin: Margin,
    pub size: FontSize,
}

impl PageSetup {
    /// Sayfa genişliği ve yüksekliği (pt).
    pub fn page_size(self) -> (f32, f32) {
        match self.paper {
            Paper::A4 => (595., 842.),
            Paper::Letter => (612., 792.),
        }
    }

    pub fn margin_pt(self) -> f32 {
        match self.margin {
            Margin::Narrow => 42.,
            Margin::Normal => 64.,
            Margin::Wide => 90.,
        }
    }

    /// Gövde yazı boyutu (pt).
    pub fn font_pt(self) -> f32 {
        match self.size {
            FontSize::Small => 9.5,
            FontSize::Normal => 11.,
            FontSize::Large => 12.5,
        }
    }
}
