use super::{OcrBackend, OcrPage};
use crate::CoreError;
use std::sync::atomic::AtomicBool;

pub(crate) struct FakeBackend {
    pub(crate) page: OcrPage,
    pub(crate) max_dimension: u32,
}

impl OcrBackend for FakeBackend {
    fn recognize(&self, _: &[u8], _: u32, _: u32, _: &AtomicBool) -> Result<OcrPage, CoreError> {
        Ok(self.page.clone())
    }

    fn max_dimension(&self) -> u32 {
        self.max_dimension
    }
}
