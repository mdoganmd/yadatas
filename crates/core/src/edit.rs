//! Sayfa listesi ve geri alma geçmişi; saf veri, belge bilmez.
use crate::drafts::{Applied, DraftSnapshot};
use crate::fields::FieldSnapshot;
use crate::marks::MarkSnapshot;
use std::sync::Arc;
use serde::{Deserialize, Serialize};

/// `rotation`: sayfanın kendi `/Rotate` değerine eklenen saat yönü dönüş (0, 90, 180, 270).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct PageRef {
    pub source: u32,
    pub page: u32,
    pub rotation: u16,
}

pub fn identity(source: u32, count: u32) -> Vec<PageRef> {
    (0..count).map(|page| PageRef { source, page, rotation: 0 }).collect()
}

pub fn page_key(r: &PageRef) -> String {
    format!("{}:{}:{}", r.source, r.page, r.rotation)
}

pub const HISTORY_LIMIT: usize = 100;

pub(crate) struct State {
    pub pages: Vec<PageRef>,
    pub page_uids: Vec<crate::PageUid>,
    pub page_info: Arc<crate::PageInfo>,
    pub marks: Arc<MarkSnapshot>,
    pub fields: Arc<FieldSnapshot>,
    pub drafts: Arc<DraftSnapshot>,
    pub applied: Arc<Vec<Applied>>,
    pub corrected_sources: Arc<std::collections::HashSet<u32>>,
}

pub struct History<T = Vec<PageRef>> {
    past: Vec<T>,
    future: Vec<T>,
}

impl<T> Default for History<T> {
    fn default() -> Self {
        Self { past: Vec::new(), future: Vec::new() }
    }
}

impl<T> History<T> {
    /// `before`: değişiklikten önceki liste. Geleceği siler; sınır aşılırsa en eski düşer.
    pub fn push(&mut self, before: T) {
        self.future.clear();
        self.past.push(before);
        if self.past.len() > HISTORY_LIMIT {
            self.past.remove(0);
        }
    }

    pub fn undo(&mut self, current: T) -> Option<T> {
        let prev = self.past.pop()?;
        self.future.push(current);
        Some(prev)
    }

    pub fn redo(&mut self, current: T) -> Option<T> {
        let next = self.future.pop()?;
        self.past.push(current);
        Some(next)
    }

    /// Kaydet sonrası: yinelenecek adımlar artık eski listeye aittir.
    pub fn clear_future(&mut self) {
        self.future.clear();
    }

    pub(crate) fn steps(&self) -> impl Iterator<Item = &T> {
        self.past.iter().chain(self.future.iter())
    }

    pub(crate) fn steps_mut(&mut self) -> impl Iterator<Item = &mut T> {
        self.past.iter_mut().chain(self.future.iter_mut())
    }

    pub(crate) fn drop_oldest(&mut self) -> bool {
        if self.past.is_empty() {
            return false;
        }
        self.past.remove(0);
        true
    }

    pub fn clear(&mut self) {
        self.past.clear();
        self.future.clear();
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }
}

impl History<Vec<PageRef>> {
    /// Geri alma ve yineleme adımlarındaki bütün sayfa başvuruları.
    pub fn pages(&self) -> impl Iterator<Item = &PageRef> {
        self.steps().flatten()
    }
}

impl History<State> {
    pub(crate) fn pages(&self) -> impl Iterator<Item = &PageRef> {
        self.steps().flat_map(|state| &state.pages)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(n: u32) -> Vec<PageRef> {
        identity(0, n)
    }

    #[test]
    fn history_undo_redo_roundtrip() {
        let mut h = History::default();
        h.push(l(1));
        assert!(h.can_undo() && !h.can_redo());
        assert_eq!(h.undo(l(2)), Some(l(1)));
        assert!(!h.can_undo() && h.can_redo());
        assert_eq!(h.redo(l(1)), Some(l(2)));
        assert_eq!(h.undo(l(2)), Some(l(1)));
    }

    #[test]
    fn push_clears_future() {
        let mut h = History::default();
        h.push(l(1));
        h.undo(l(2));
        assert!(h.can_redo());
        h.push(l(3));
        assert!(!h.can_redo());
    }

    #[test]
    fn history_is_capped_at_100() {
        let mut h = History::default();
        for i in 0..101 {
            h.push(l(i + 1));
        }
        let mut cur = l(999);
        for _ in 0..100 {
            cur = h.undo(cur).expect("undo available");
        }
        assert!(h.undo(cur).is_none());
    }

    #[test]
    fn page_key_format() {
        assert_eq!(page_key(&PageRef { source: 1, page: 4, rotation: 90 }), "1:4:90");
    }
}
