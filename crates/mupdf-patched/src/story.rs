use std::ffi::{c_void, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};

use mupdf_sys::*;

use crate::{context, Buffer, Device, Error, Matrix, Rect};

/// Bellek içi dosya ağacı (`fz_tree_archive`): hikâyenin resim ve yazı tipi adlarını bayt olarak verir; diske çıkmaz.
#[derive(Debug)]
pub struct TreeArchive {
    inner: *mut fz_archive,
}

impl TreeArchive {
    pub fn new() -> Result<Self, Error> {
        unsafe { ffi_try!(mupdf_new_tree_archive(context())) }.map(|inner| Self { inner })
    }

    pub fn add(&mut self, name: &str, data: &[u8]) -> Result<(), Error> {
        let c_name = CString::new(name)?;
        unsafe { ffi_try!(mupdf_tree_archive_add_data(context(), self.inner, c_name.as_ptr(), data.as_ptr(), data.len())) }
    }
}

impl Drop for TreeArchive {
    fn drop(&mut self) {
        unsafe { fz_drop_archive(context(), self.inner) };
    }
}

/// `fz_story_positions`'ın bildirdiği bir öğe (başlık ya da `id`/`href` taşıyan öğe).
#[derive(Debug, Clone)]
pub struct StoryPosition {
    pub depth: i32,
    /// 0 başlık değil, 1-6 `h1`-`h6`.
    pub heading: i32,
    pub id: Option<String>,
    pub href: Option<String>,
    pub rect: Rect,
    pub text: Option<String>,
    pub opens: bool,
    pub closes: bool,
    /// Kaçıncı dikdörtgene (yerleştirme turuna) düştüğü; 1'den başlar.
    pub rectangle_num: i32,
}

/// HTML'i dikdörtgen dikdörtgen sayfalara dizen MuPDF "hikâyesi".
#[derive(Debug)]
pub struct Story {
    inner: *mut fz_story,
    // Hikâye arşive kendi referansını tutar; yine de tür ömrü boyunca bellekte kalsın.
    _archive: TreeArchive,
}

/// Geri çağrının topladıkları; panik olduysa `panicked` işaretlenir ve `positions` hata döner.
struct Collector {
    out: Vec<StoryPosition>,
    panicked: bool,
}

unsafe extern "C" fn collect_position(_ctx: *mut fz_context, arg: *mut c_void, pos: *const fz_story_element_position) {
    let collector = unsafe { &mut *(arg as *mut Collector) };
    // Geri çağrı fz_try dışından çağrılır: Rust paniği C çerçevesine sızmasın.
    let caught = catch_unwind(AssertUnwindSafe(|| {
        let out = &mut collector.out;
        let p = unsafe { &*pos };
        let text = |s: *const std::os::raw::c_char| (!s.is_null()).then(|| unsafe { CStr::from_ptr(s) }.to_string_lossy().into_owned());
        out.push(StoryPosition {
            depth: p.depth,
            heading: p.heading,
            id: text(p.id),
            href: text(p.href),
            rect: p.rect.into(),
            text: text(p.text),
            opens: p.open_close & 1 != 0,
            closes: p.open_close & 2 != 0,
            rectangle_num: p.rectangle_num,
        });
    }));
    if caught.is_err() {
        collector.panicked = true;
    }
}

impl Story {
    /// `em`: gövde yazı boyutu (pt). `archive`: `src`/`@font-face` adlarının çözüldüğü yer.
    pub fn new(html: &str, css: &str, em: f32, archive: TreeArchive) -> Result<Self, Error> {
        let buf = Buffer::from_bytes(html.as_bytes())?;
        let c_css = CString::new(css)?;
        let inner = unsafe { ffi_try!(mupdf_new_story(context(), buf.inner, c_css.as_ptr(), em, archive.inner)) }?;
        Ok(Self { inner, _archive: archive })
    }

    /// Dikdörtgene sığdırır. Dönüş: (daha sığacak içerik var mı, kullanılan alan).
    pub fn place(&mut self, rect: Rect) -> Result<(bool, Rect), Error> {
        let mut filled = fz_rect { x0: 0.0, y0: 0.0, x1: 0.0, y1: 0.0 };
        let more = unsafe { ffi_try!(mupdf_place_story(context(), self.inner, rect.into(), &mut filled)) }?;
        Ok((more != 0, filled.into()))
    }

    /// Her `place`'ten sonra, `draw`'dan önce çağrılmalı (çizimden sonra bu parça için boş döner).
    pub fn positions(&mut self) -> Result<Vec<StoryPosition>, Error> {
        let mut collector = Collector { out: Vec::new(), panicked: false };
        unsafe {
            ffi_try!(mupdf_story_positions(context(), self.inner, Some(collect_position), (&mut collector as *mut Collector).cast()))
        }?;
        if collector.panicked {
            return Err(Error::InvalidArgument("story position callback panicked".into()));
        }
        Ok(collector.out)
    }

    /// Bir sonraki sayfanın başlangıç konumu anahtarı; `draw`'dan sonra okunur. Aynı anahtar iki ardışık sayfada
    /// görülürse dizgi ilerlemiyordur.
    pub fn restart_key(&self) -> [usize; 3] {
        let mut key = [0usize; 3];
        unsafe { fz_story_restart_key(self.inner, key.as_mut_ptr()) };
        key
    }

    pub fn draw(&mut self, device: &Device, ctm: &Matrix) -> Result<(), Error> {
        unsafe { ffi_try!(mupdf_draw_story(context(), self.inner, device.dev, ctm.into())) }
    }
}

impl Drop for Story {
    fn drop(&mut self) {
        unsafe { fz_drop_story(context(), self.inner) };
    }
}
