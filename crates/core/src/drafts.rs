//! Silme taslakları: sayfa başına dikdörtgenler; geçmişin parçasıdır, dosyaya yazılmaz.
use crate::edit::PageRef;
use crate::marks::MarkPage;
use crate::text::{rotate_rect, RectPt};
use crate::workspace::{rotated, Workspace};
use crate::CoreError;
use std::collections::HashMap;
use std::sync::Arc;

/// Bir istekte en çok taslak sayısı.
const MAX_PER_REQUEST: usize = 10_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DraftId(pub u64);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Fill {
    #[default]
    White,
    Black,
    TextOnly,
}

/// `rect`: 2A çerçevesinde (döndürülmemiş kaynak sayfa, CropBox köşesi başlangıç, y aşağı).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Draft {
    pub id: DraftId,
    pub rect: RectPt,
    pub fill: Fill,
}

/// `page`: liste sırası; `rect`: ekran (döndürülmüş) çerçevesi.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DraftView {
    pub page: u32,
    pub id: DraftId,
    pub rect: RectPt,
    pub fill: Fill,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DraftOp {
    /// Tek geçmiş adımı: (liste sırası, ekran dikdörtgeni, renk).
    Add(Vec<(u32, RectPt, Fill)>),
    /// Liste sırası: ekran dikdörtgeninin ait olduğu sayfa (kopyaların dönüşü farklı olabilir).
    Update(u32, DraftId, RectPt, Fill),
    /// Listedeki bütün taslakların rengini tek geçmiş adımında değiştirir.
    UpdateFill(Fill),
    /// Tek geçmiş adımı.
    Delete(Vec<DraftId>),
}

#[derive(Clone, Debug)]
pub struct DraftResult {
    pub info: crate::DocInfo,
    pub drafts: Vec<DraftView>,
}

pub(crate) type DraftSnapshot = HashMap<MarkPage, Arc<Vec<Draft>>>;

/// Sil kaydı (sayfa başına). Bu veriler içeriktir: günlüğe ve hata metnine yazılmaz, yalnız bellekte durur.
#[derive(Clone, Default, PartialEq)]
pub struct Applied {
    /// Silinmiş kopyadaki (kaynak, sayfa).
    pub page: MarkPage,
    /// Bu sayfada uygulanan taslak sayısı.
    pub places: u32,
    /// Silinen metinler: her taslağın altındaki metin, kaldırılan açıklamaların `/Contents`'i ve alan değerleri.
    pub removed: Vec<String>,
    /// Kaldırılan not, işaret ve form alanı sayısı.
    pub objects: u32,
    /// Silinmeyen harfler, döndürülmemiş sayfa çerçevesinde (2A çerçevesi).
    pub kept: Vec<(char, crate::QuadPt)>,
    /// Her silinen dizginin silinmiş sayfada hâlâ kaç kez geçtiği (işaretlenmemiş yerde aynı metin).
    pub left: Vec<(String, u32)>,
    /// Silinen alanlar (büyütülmüş), taslak çerçevesinde: kayıtta içlerinde harf kalmamalı.
    pub rects: Vec<crate::RectPt>,
    /// Yalnız-metin alanları, küçültülmüş harf sınırıyla denetlenir.
    pub text_only_rects: Vec<crate::RectPt>,
    /// Silinen harflerin dokunduğu etiketli parçalar (MuPDF'ten (tür, a, b) üçlüleri): kayıtta yeniden açılan dosyada bu parçalarda
    /// `/ActualText`, `/Alt`, `/E`, `/T` kalmamalı. Tür 0: `YadatasSpan<a>` özelliği; tür 1: yapı öğesi (a: StructParents, b: MCID).
    pub touched: Vec<i32>,
}

/// İçerik (silinen metin, harfler) hata ayıklama çıktısına girmez; yalnız sayılar.
impl std::fmt::Debug for Applied {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Applied")
            .field("page", &self.page)
            .field("places", &self.places)
            .field("objects", &self.objects)
            .field("removed", &self.removed.len())
            .field("kept", &self.kept.len())
            .field("left", &self.left.len())
            .finish()
    }
}

fn close(a: &RectPt, b: &RectPt) -> bool {
    [(a.x, b.x), (a.y, b.y), (a.w, b.w), (a.h, b.h)].iter().all(|(p, q)| (p - q).abs() < 1e-3)
}

impl Workspace {
    /// Listedeki bütün sayfaların taslakları, liste sırasıyla; aynı kaynak sayfasının kopyaları taslakları paylaşır.
    pub fn drafts(&self) -> Vec<DraftView> {
        let mut out = Vec::new();
        for (index, entry) in self.list.iter().enumerate() {
            let key = (entry.source, entry.page);
            let (Some(drafts), Some(_)) = (self.drafts.get(&key), self.mark_store.rotations.get(&key)) else { continue };
            let (size, total) = self.mark_geometry(*entry);
            out.extend(drafts.iter().map(|d| DraftView { page: index as u32, id: d.id, rect: rotate_rect(d.rect, size, total), fill: d.fill }));
        }
        out
    }

    pub(crate) fn draft_count(&self) -> u32 {
        if self.drafts.is_empty() {
            return 0;
        }
        let mut seen = std::collections::HashSet::new();
        self.list.iter().filter(|r| seen.insert((r.source, r.page))).filter_map(|r| self.drafts.get(&(r.source, r.page))).map(|d| d.len() as u32).sum()
    }

    /// Döndürülmemiş sayfa boyutu ve toplam dönüş; ek açıklamaları yüklemeden (eklemelere dokunmaz).
    pub(crate) fn frame(&self, page: PageRef) -> Result<(crate::SizePt, u16), CoreError> {
        let key = (page.source, page.page);
        let source = &self.sources[page.source as usize];
        let rotation = match self.mark_store.rotations.get(&key) {
            Some(r) => *r,
            None => crate::marks_read::source_rotation(&source.doc, page.page)?,
        };
        Ok((rotated(source.sizes[page.page as usize], rotation), (rotation + page.rotation) % 360))
    }

    /// Ekran dikdörtgenini önce ekrandaki sayfa kutusuna kırpar, sonra sayfa çerçevesine çevirir.
    fn to_page_frame(&self, page: PageRef, screen: RectPt) -> Result<RectPt, CoreError> {
        let RectPt { x, y, w, h } = screen;
        if ![x, y, w, h].iter().all(|v| v.is_finite()) || w < 1. || h < 1. {
            return Err(CoreError::InvalidDraft);
        }
        let (size, total) = self.frame(page)?;
        let view = rotated(size, total);
        let (x0, y0) = (x.max(0.), y.max(0.));
        let (x1, y1) = ((x + w).min(view.width), (y + h).min(view.height));
        if !(x1 > x0 && y1 > y0) {
            return Err(CoreError::InvalidDraft);
        }
        Ok(rotate_rect(RectPt { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }, view, (360 - total) % 360))
    }

    pub fn apply_draft(&mut self, op: DraftOp) -> Result<DraftResult, CoreError> {
        let mut snapshot = (*self.drafts).clone();
        let mut next = self.next_draft;
        let changed = match op {
            DraftOp::Add(items) => {
                if items.len() > MAX_PER_REQUEST {
                    return Err(CoreError::InvalidDraft);
                }
                // Önce hepsi denetlenir (ek açıklamalar yüklenmeden); hata durumunda hiçbir şey değişmez.
                let mut staged = Vec::with_capacity(items.len());
                for (index, rect, fill) in items {
                    let page = self.page_ref(index)?;
                    staged.push(((page.source, page.page), self.to_page_frame(page, rect)?, fill));
                }
                let last = next.checked_add(staged.len() as u64).ok_or_else(|| CoreError::Internal("draft ids exhausted".into()))?;
                for (key, _, _) in &staged {
                    self.load_marks(*key)?;
                }
                for (key, rect, fill) in &staged {
                    next += 1;
                    Arc::make_mut(snapshot.entry(*key).or_default()).push(Draft { id: DraftId(next), rect: *rect, fill: *fill });
                }
                debug_assert_eq!(next, last);
                !staged.is_empty()
            }
            DraftOp::Update(index, id, rect, fill) => {
                let page = self.page_ref(index)?;
                let (key, i) = find(&snapshot, id).ok_or(CoreError::DraftNotFound)?;
                if key != (page.source, page.page) {
                    return Err(CoreError::DraftNotFound);
                }
                let rect = self.to_page_frame(page, rect)?;
                let old = snapshot[&key][i];
                if close(&old.rect, &rect) && old.fill == fill {
                    false
                } else {
                    Arc::make_mut(snapshot.get_mut(&key).unwrap())[i] = Draft { id, rect, fill };
                    true
                }
            }
            DraftOp::UpdateFill(fill) => {
                let mut seen = std::collections::HashSet::new();
                let mut changed = false;
                for page in &self.list {
                    let key = (page.source, page.page);
                    if !seen.insert(key) {
                        continue;
                    }
                    if let Some(drafts) = snapshot.get_mut(&key) {
                        if drafts.iter().any(|draft| draft.fill != fill) {
                            for draft in Arc::make_mut(drafts) {
                                draft.fill = fill;
                            }
                            changed = true;
                        }
                    }
                }
                changed
            }
            DraftOp::Delete(ids) => {
                if ids.len() > MAX_PER_REQUEST {
                    return Err(CoreError::InvalidDraft);
                }
                let want: std::collections::HashSet<DraftId> = ids.iter().copied().collect();
                let (mut found, mut affected) = (0, Vec::new());
                for (key, drafts) in &snapshot {
                    let n = drafts.iter().filter(|d| want.contains(&d.id)).count();
                    if n > 0 {
                        found += n;
                        affected.push(*key);
                    }
                }
                if found != want.len() {
                    return Err(CoreError::DraftNotFound);
                }
                for key in affected {
                    let drafts = Arc::make_mut(snapshot.get_mut(&key).unwrap());
                    drafts.retain(|d| !want.contains(&d.id));
                    if drafts.is_empty() {
                        snapshot.remove(&key);
                    }
                }
                !want.is_empty()
            }
        };
        if changed {
            self.history.push(self.state());
            self.drafts = Arc::new(snapshot);
            self.next_draft = next;
            self.release_unreferenced();
        }
        Ok(DraftResult { info: self.info(), drafts: self.drafts() })
    }
}

fn find(snapshot: &DraftSnapshot, id: DraftId) -> Option<(MarkPage, usize)> {
    snapshot.iter().find_map(|(key, drafts)| drafts.iter().position(|d| d.id == id).map(|i| (*key, i)))
}
