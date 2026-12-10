//! PDF → Markdown çevirici: `extract` MuPDF'ten ara modeli çıkarır, `rules` saf kurallarla Markdown yazar.
mod extract;
mod layout;
#[cfg(test)]
mod layout_tests;
#[cfg(test)]
mod extract_tests;
mod model;
pub(crate) mod publish;
mod rules;
#[cfg(test)]
mod roundtrip_tests;
#[cfg(test)]
mod rules_tests;

pub(crate) use extract::{page_model, page_model_with, ImageSink};
pub(crate) use model::{Block, MdPages, PageModel};
pub(crate) use rules::{kept_images, to_markdown, MdOptions};
