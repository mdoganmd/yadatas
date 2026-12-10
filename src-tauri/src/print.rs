//! Windows GDI ile yazdırma: yazıcı listesi, kâğıt bilgisi, "Yazıcı ayarları" ve basım işi (ilerleme + iptal).
//! Belge başka bir programa verilmez; sayfalar uygulamanın kendi kodunda çizilip GDI'ya basılır.
use crate::dto::{
    ColorDto, CurrentDto, DuplexDto, ErrorDto, OrientationDto, PaperDto, PaperSizeDto, PrintProgressDto, PrintRequestDto, PrintResultDto,
    PrinterCapsDto, PrintersDto, RectDto, ScaleDto,
};
use crate::sessions::Sessions;
use pdf_core::{DocWorker, SizePt};
use place::{place_in_sheet, render_scale, sheet_landscape, Orientation, PaperPx, Scale};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use tauri::{AppHandle, Emitter, Manager, State};
use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::{
    CreateDCW, DeleteDC, GetDeviceCaps, ResetDCW, SetBrushOrgEx, SetStretchBltMode, StretchDIBits, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DEVMODEW, DIB_RGB_COLORS, DMCOLLATE_TRUE, DMCOLOR_COLOR, DMCOLOR_MONOCHROME, DMDUP_HORIZONTAL, DMDUP_SIMPLEX, DMDUP_VERTICAL,
    DMORIENT_LANDSCAPE, DMORIENT_PORTRAIT, DM_COLLATE, DM_COLOR, DM_COPIES, DM_DUPLEX, DM_FORMNAME, DM_IN_BUFFER, DM_IN_PROMPT,
    DM_ORIENTATION, DM_OUT_BUFFER, DM_PAPERLENGTH, DM_PAPERSIZE, DM_PAPERWIDTH, HALFTONE, HDC, HORZRES, LOGPIXELSX, LOGPIXELSY,
    PHYSICALHEIGHT, PHYSICALOFFSETX, PHYSICALOFFSETY, PHYSICALWIDTH, SRCCOPY, VERTRES,
};
use windows::Win32::Graphics::Printing::{
    ClosePrinter, DocumentPropertiesW, EnumPrintersW, GetDefaultPrinterW, OpenPrinterW, PRINTER_ENUM_CONNECTIONS, PRINTER_ENUM_LOCAL,
    PRINTER_HANDLE, PRINTER_INFO_4W,
};
use windows::Win32::Storage::Xps::{
    AbortDoc, DeviceCapabilitiesW, EndDoc, EndPage, StartDocW, StartPage, DC_COLORDEVICE, DC_COPIES, DC_DUPLEX, DC_PAPERNAMES, DC_PAPERS,
    DC_PAPERSIZE, DOCINFOW, PRINTER_DEVICE_CAPABILITIES,
};

/// Çizim çözünürlüğü üst sınırı: A4 600 dpi ≈ 140 MB; GDI zaten yazıcıya indirgeyerek basar.
pub const PRINT_DPI_MAX: u32 = 300;

const PRINT_FAILED: &str = "print_failed";
const NO_PRINTER: ErrorDto = ErrorDto { code: "no_printer", page: None, draft: None, reason: None };

pub fn render_dpi(logpixels: u32) -> u32 {
    logpixels.clamp(1, PRINT_DPI_MAX)
}

pub fn rgba_to_bgra(buf: &mut [u8]) {
    for px in buf.as_chunks_mut::<4>().0.iter_mut() {
        px.swap(0, 2);
    }
}

/// DEVMODE'a yazılacak kopya sayısı: sürücü yapıyorsa istenen, yapmıyorsa 1 (saklı ayardaki kopya sayısı sızmasın).
pub fn devmode_copies(copies: u16, driver_copies: bool) -> i16 {
    if driver_copies {
        copies.min(i16::MAX as u16) as i16
    } else {
        1
    }
}

/// İstek geçerli mi: boş sayfa listesi, 0 kopya, aralık dışı sayfa ya da `Percent(0)` geçersizdir.
pub fn request_valid(req: &PrintRequestDto, page_count: u32) -> bool {
    !req.pages.is_empty()
        && req.copies > 0
        && req.pages.iter().all(|&p| p < page_count)
        && !matches!(req.scale, ScaleDto::Percent(0))
        && matches!(req.pages_per_sheet, 1 | 2 | 4 | 6)
}

/// Kâğıtlar sırayla: sayfalar `per_sheet`'lik gruplara bölünür (sonuncu eksik kalabilir).
/// Sürücü kopyayı kendisi yapmıyorsa kâğıtlar harmanlı olarak `copies` kez tekrarlanır.
pub fn sheet_sequence(pages: &[u32], per_sheet: u8, copies: u16, driver_copies: bool) -> Vec<Vec<u32>> {
    let n = if driver_copies { 1 } else { usize::from(copies.max(1)) };
    let sheets: Vec<Vec<u32>> = pages.chunks(usize::from(per_sheet.max(1))).map(<[u32]>::to_vec).collect();
    std::iter::repeat_n(sheets, n).flatten().collect()
}

pub mod place {
    use super::SizePt;
    #[derive(Debug, Clone, Copy, PartialEq)]
    pub enum Scale {
        Fit,
        Actual,
        Percent(u16),
    }
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Orientation {
        Auto,
        Portrait,
        Landscape,
    }
    /// Yazdırılabilir alan (aygıt pikseli) ve çözünürlük.
    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct PaperPx {
        pub w: i32,
        pub h: i32,
        pub dpi_x: f32,
        pub dpi_y: f32,
    }
    /// Yazdırılabilir alanın sol üstüne göre.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct RectPx {
        pub x: i32,
        pub y: i32,
        pub w: i32,
        pub h: i32,
    }

    /// `Fit`: oran korunarak sığar, ortalanır. `Actual`/`Percent`: sol üstten; taşan GDI kırpma bölgesinde kesilir.
    pub fn place(page: SizePt, paper: PaperPx, scale: Scale) -> RectPx {
        let nat_w = f64::from(page.width) * f64::from(paper.dpi_x) / 72.0;
        let nat_h = f64::from(page.height) * f64::from(paper.dpi_y) / 72.0;
        let px = |v: f64| (v.round() as i32).max(1);
        match scale {
            Scale::Fit => {
                let s = (f64::from(paper.w) / nat_w).min(f64::from(paper.h) / nat_h);
                let (w, h) = (px(nat_w * s), px(nat_h * s));
                RectPx { x: (paper.w - w) / 2, y: (paper.h - h) / 2, w, h }
            }
            Scale::Actual => RectPx { x: 0, y: 0, w: px(nat_w), h: px(nat_h) },
            Scale::Percent(p) => {
                let k = f64::from(p) / 100.0;
                RectPx { x: 0, y: 0, w: px(nat_w * k), h: px(nat_h * k) }
            }
        }
    }

    /// Çizim ölçeği (piksel/pt): kâğıttaki yerleşimde `render_dpi` çözünürlüğü verir; kâğıttan büyük yerleşimde
    /// (Actual/Percent) bitmap kâğıdın piksel alanını aşmaz (yalnız görünen kısım basılır).
    pub fn render_scale(page: SizePt, paper: PaperPx, r: RectPx, render_dpi: u32) -> f32 {
        let k = f64::from(render_dpi) / f64::from(paper.dpi_x);
        let mut s = f64::from(r.w) / f64::from(page.width) * k;
        if r.w > paper.w || r.h > paper.h {
            let cap = f64::from(paper.w) * f64::from(paper.h) * k * k;
            s = s.min((cap / (f64::from(page.width) * f64::from(page.height))).sqrt());
        }
        s as f32
    }

    pub fn landscape_for(page: SizePt, o: Orientation) -> bool {
        match o {
            Orientation::Auto => page.width > page.height,
            Orientation::Portrait => false,
            Orientation::Landscape => true,
        }
    }

    /// Kâğıdın yönü. Kâğıt başına 1 sayfada ilk sayfanın şekline uyar; fazlasında "Otomatik" önerilen yöndür
    /// (2 ve 6 yatay, 4 dikey), böylece bir işin bütün kâğıtları aynı yönde basılır.
    pub fn sheet_landscape(per_sheet: u8, first: SizePt, o: Orientation) -> bool {
        match (per_sheet, o) {
            (1, _) => landscape_for(first, o),
            (n, Orientation::Auto) => n != 4,
            (_, o) => landscape_for(first, o),
        }
    }

    /// Kâğıt başına sayfa ızgarası (sütun, satır); `landscape` kâğıdın basılan yönü.
    pub fn nup_grid(per_sheet: u8, landscape: bool) -> (i32, i32) {
        match per_sheet {
            2 => (2, 1),
            4 => (2, 2),
            6 if landscape => (3, 2),
            6 => (2, 3),
            _ => (1, 1),
        }
    }

    /// Bölmeler arasındaki boşluk (pt).
    pub const NUP_GAP_PT: f64 = 6.0;

    /// Basılabilir alanı ızgaraya eşit bölmelere ayırır (soldan sağa, sonra alt satır).
    pub fn nup_cells(paper: PaperPx, per_sheet: u8, landscape: bool) -> Vec<RectPx> {
        let (cols, rows) = nup_grid(per_sheet, landscape);
        let gap = |dpi: f32| (NUP_GAP_PT * f64::from(dpi) / 72.0).round() as i32;
        let (gx, gy) = (gap(paper.dpi_x), gap(paper.dpi_y));
        let (w, h) = ((paper.w - gx * (cols - 1)) / cols, (paper.h - gy * (rows - 1)) / rows);
        (0..rows).flat_map(|r| (0..cols).map(move |c| RectPx { x: c * (w + gx), y: r * (h + gy), w, h })).collect()
    }

    /// Sayfanın kâğıttaki yeri ve çizim ölçeğinin dayanacağı alan. Kâğıt başına 1'de `scale` geçerli;
    /// fazlasında sayfa kendi bölmesine sığdırılıp yatayda ortalanır, dikeyde bölmenin üstüne yaslanır (`scale` yok sayılır).
    pub fn place_in_sheet(page: SizePt, paper: PaperPx, per_sheet: u8, landscape: bool, slot: usize, scale: Scale) -> (RectPx, PaperPx) {
        if per_sheet == 1 {
            return (place(page, paper, scale), paper);
        }
        let cell = nup_cells(paper, per_sheet, landscape)[slot];
        let area = PaperPx { w: cell.w, h: cell.h, ..paper };
        let r = place(page, area, Scale::Fit);
        (RectPx { x: cell.x + r.x, y: cell.y, ..r }, area)
    }
}

impl From<&ScaleDto> for Scale {
    fn from(s: &ScaleDto) -> Scale {
        match s {
            ScaleDto::Fit => Scale::Fit,
            ScaleDto::Actual => Scale::Actual,
            ScaleDto::Percent(p) => Scale::Percent(*p),
        }
    }
}
impl From<&OrientationDto> for Orientation {
    fn from(o: &OrientationDto) -> Orientation {
        match o {
            OrientationDto::Auto => Orientation::Auto,
            OrientationDto::Portrait => Orientation::Portrait,
            OrientationDto::Landscape => Orientation::Landscape,
        }
    }
}

// ---- Tauri durumu ----

/// Son "Yazıcı ayarları" seçimi ve çalışan iş (aynı anda tek basım).
#[derive(Default)]
pub struct PrintState {
    saved: Mutex<Option<(String, Vec<u8>)>>,
    job: Mutex<Option<(u32, Arc<AtomicBool>)>>,
}

/// Çalışan işi kaydeder; düşünce (hata ve panikte de) kaydı siler.
pub struct JobGuard(AppHandle);
impl Drop for JobGuard {
    fn drop(&mut self) {
        *lock(&self.0.state::<PrintState>().job) = None;
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl PrintState {
    pub(crate) fn cancel_docs(&self, docs: &[u32]) {
        if let Some((id, flag)) = lock(&self.job).as_ref() {
            if docs.contains(id) {
                flag.store(true, Ordering::SeqCst);
            }
        }
    }

    fn begin(&self, app: &AppHandle, doc_id: u32) -> Result<(JobGuard, Arc<AtomicBool>), ErrorDto> {
        let mut job = lock(&self.job);
        if job.is_some() {
            return Err(ErrorDto { code: "print_busy", page: None, draft: None, reason: None });
        }
        let flag = Arc::new(AtomicBool::new(false));
        *job = Some((doc_id, flag.clone()));
        Ok((JobGuard(app.clone()), flag))
    }
    fn saved_for(&self, printer: &str) -> Option<Vec<u8>> {
        lock(&self.saved).as_ref().filter(|(p, _)| p == printer).map(|(_, d)| d.clone())
    }
}

// ---- Win32 yardımcıları ----

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// DEVMODEW + sürücü ek verisi; 8 bayta hizalı.
#[derive(Clone)]
struct DevMode(Vec<u64>);

impl DevMode {
    fn zeroed(bytes: usize) -> DevMode {
        DevMode(vec![0; bytes.div_ceil(8)])
    }
    fn from_bytes(b: &[u8]) -> Option<DevMode> {
        if b.len() < std::mem::size_of::<DEVMODEW>() {
            return None;
        }
        let mut d = DevMode::zeroed(b.len());
        d.as_bytes_mut()[..b.len()].copy_from_slice(b);
        let total = d.header().dmSize as usize + d.header().dmDriverExtra as usize;
        (total <= b.len()).then_some(d)
    }
    fn as_bytes_mut(&mut self) -> &mut [u8] {
        // SAFETY: u64 dizisi bayt olarak okunabilir/yazılabilir.
        unsafe { std::slice::from_raw_parts_mut(self.0.as_mut_ptr().cast::<u8>(), self.0.len() * 8) }
    }
    fn header(&self) -> &DEVMODEW {
        // SAFETY: tampon en az DEVMODEW kadar (zeroed/from_bytes/DocumentPropertiesW boyutu) ve 8 bayta hizalı.
        unsafe { &*self.0.as_ptr().cast::<DEVMODEW>() }
    }
    fn header_mut(&mut self) -> &mut DEVMODEW {
        // SAFETY: header ile aynı.
        unsafe { &mut *self.0.as_mut_ptr().cast::<DEVMODEW>() }
    }
    fn as_ptr(&self) -> *const DEVMODEW {
        self.0.as_ptr().cast()
    }
    /// Saklanacak bayt dizisi: dmSize + dmDriverExtra.
    fn saved_bytes(&mut self) -> Vec<u8> {
        let n = (self.header().dmSize as usize + self.header().dmDriverExtra as usize).min(self.0.len() * 8);
        self.as_bytes_mut()[..n].to_vec()
    }
    fn set_orientation(&mut self, landscape: bool) {
        let dm = self.header_mut();
        dm.dmFields |= DM_ORIENTATION;
        let v = if landscape { DMORIENT_LANDSCAPE } else { DMORIENT_PORTRAIT };
        dm.Anonymous1.Anonymous1.dmOrientation = v as i16;
    }
    fn set_copies(&mut self, n: i16) {
        let dm = self.header_mut();
        dm.dmFields |= DM_COPIES | DM_COLLATE;
        dm.dmCollate = DMCOLLATE_TRUE;
        dm.Anonymous1.Anonymous1.dmCopies = n;
    }
}

struct PrinterHandle(PRINTER_HANDLE);
impl Drop for PrinterHandle {
    fn drop(&mut self) {
        // SAFETY: tutamak OpenPrinterW'dan geldi.
        let _ = unsafe { ClosePrinter(self.0) };
    }
}

/// `DocumentPropertiesW`: dönüş (çıkış DEVMODE, IDOK/IDCANCEL). `hwnd` verilirse `DM_IN_PROMPT` ile pencere açar.
fn doc_props(hwnd: Option<HWND>, name: &[u16], input: Option<&DevMode>) -> Option<(DevMode, i32)> {
    let mut h = PRINTER_HANDLE::default();
    // SAFETY: name sonlandırılmış geniş dizgi; h çıkış tutamağı.
    unsafe { OpenPrinterW(PCWSTR(name.as_ptr()), &mut h, None).ok()? };
    let _guard = PrinterHandle(h);
    let p = PCWSTR(name.as_ptr());
    // SAFETY: boyut sorgusu (çıkış tamponu yok).
    let size = unsafe { DocumentPropertiesW(hwnd, h, p, None, None, 0) };
    if (size as usize) < std::mem::size_of::<DEVMODEW>() || size < 0 {
        return None;
    }
    let mut out = DevMode::zeroed(size as usize);
    let mut flags = DM_OUT_BUFFER.0;
    if hwnd.is_some() {
        flags |= DM_IN_PROMPT.0;
    }
    if input.is_some() {
        flags |= DM_IN_BUFFER.0;
    }
    // SAFETY: out `size` bayt (8'e yuvarlı); input geçerli DEVMODE.
    let r = unsafe {
        DocumentPropertiesW(hwnd, h, p, Some(out.0.as_mut_ptr().cast::<DEVMODEW>()), input.map(|d| d.as_ptr()), flags)
    };
    (r >= 0).then_some((out, r))
}

/// Saklı ayar verilmişse o; yoksa yazıcının varsayılanı.
fn devmode_for(printer: &str, saved: Option<&[u8]>) -> Option<DevMode> {
    match saved.and_then(DevMode::from_bytes) {
        Some(d) => Some(d),
        None => doc_props(None, &wide(printer), None).map(|(d, _)| d),
    }
}

fn current_settings(dm: &DevMode, color_device: bool) -> CurrentDto {
    let h = dm.header();
    // SAFETY: yazıcı DEVMODE'unun yazdırma alanları okunur.
    let paper = unsafe { h.Anonymous1.Anonymous1.dmPaperSize } as u16;
    let color = if h.dmFields.contains(DM_COLOR) { h.dmColor == DMCOLOR_COLOR } else { color_device };
    CurrentDto {
        color: if color { ColorDto::Color } else { ColorDto::Mono },
        duplex: match if h.dmFields.contains(DM_DUPLEX) { h.dmDuplex } else { DMDUP_SIMPLEX } {
            DMDUP_VERTICAL => DuplexDto::Long,
            DMDUP_HORIZONTAL => DuplexDto::Short,
            _ => DuplexDto::Simplex,
        },
        paper: (h.dmFields.contains(DM_PAPERSIZE) && paper != 0).then_some(paper),
    }
}

fn apply_settings(dm: &mut DevMode, caps: &PrinterCapsDto, color: Option<ColorDto>, duplex: Option<DuplexDto>, paper: Option<u16>) {
    apply_picks(
        dm,
        color.filter(|_| caps.color),
        duplex.filter(|_| caps.duplex),
        paper.filter(|id| caps.papers.iter().any(|p| p.id == *id)),
    );
}

fn apply_picks(dm: &mut DevMode, color: Option<ColorDto>, duplex: Option<DuplexDto>, paper: Option<u16>) {
    let h = dm.header_mut();
    if let Some(color) = color {
        h.dmColor = match color {
            ColorDto::Color => DMCOLOR_COLOR,
            ColorDto::Mono => DMCOLOR_MONOCHROME,
        };
        h.dmFields |= DM_COLOR;
    }
    if let Some(duplex) = duplex {
        h.dmDuplex = match duplex {
            DuplexDto::Simplex => DMDUP_SIMPLEX,
            DuplexDto::Long => DMDUP_VERTICAL,
            DuplexDto::Short => DMDUP_HORIZONTAL,
        };
        h.dmFields |= DM_DUPLEX;
    }
    if let Some(paper) = paper {
        apply_paper(dm, paper);
    }
}

fn apply_paper(dm: &mut DevMode, paper: u16) {
    let dm = dm.header_mut();
    dm.dmFields &= !(DM_PAPERLENGTH | DM_PAPERWIDTH | DM_FORMNAME);
    dm.Anonymous1.Anonymous1.dmPaperLength = 0;
    dm.Anonymous1.Anonymous1.dmPaperWidth = 0;
    dm.dmFormName.fill(0);
    dm.Anonymous1.Anonymous1.dmPaperSize = paper as i16;
    dm.dmFields |= DM_PAPERSIZE;
}

fn paper_names(buffer: &[u16]) -> Vec<String> {
    buffer
        .as_chunks::<64>().0.iter()
        .map(|name| {
            let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
            String::from_utf16_lossy(&name[..end]).trim_end().to_string()
        })
        .collect()
}

fn paper_size(id: u16, name: String, size: POINT) -> PaperSizeDto {
    PaperSizeDto { id, name, width_mm: size.x as f32 / 10.0, height_mm: size.y as f32 / 10.0 }
}

fn device_cap(name: &[u16], dm: &DevMode, cap: PRINTER_DEVICE_CAPABILITIES, out: Option<PWSTR>) -> i32 {
    // SAFETY: name sonlandırılmıştır; dm geçerlidir; çıkış tamponu sorgulanan boyutta çağıran tarafından ayrılır.
    unsafe { DeviceCapabilitiesW(PCWSTR(name.as_ptr()), PCWSTR::null(), cap, out, Some(dm.as_ptr())) }
}

fn capability_supported(result: i32) -> bool {
    result != 0
}

fn query_buffer<T: Default + Clone>(
    cap: PRINTER_DEVICE_CAPABILITIES,
    stride: usize,
    query: &mut impl FnMut(PRINTER_DEVICE_CAPABILITIES, Option<PWSTR>) -> i32,
) -> Option<Vec<T>> {
    let count = query(cap, None);
    if count <= 0 {
        return None;
    }
    let capacity = count as usize + 16;
    let mut buffer = vec![T::default(); capacity * stride];
    let returned = query(cap, Some(PWSTR(buffer.as_mut_ptr().cast())));
    if returned < 0 || (cap == DC_PAPERNAMES && returned == 0) {
        return None;
    }
    buffer.truncate((returned as usize).min(capacity) * stride);
    Some(buffer)
}

fn query_papers(query: &mut impl FnMut(PRINTER_DEVICE_CAPABILITIES, Option<PWSTR>) -> i32) -> Vec<PaperSizeDto> {
    let Some(ids) = query_buffer::<u16>(DC_PAPERS, 1, query) else {
        return Vec::new();
    };
    let Some(sizes) = query_buffer::<POINT>(DC_PAPERSIZE, 1, query) else {
        return Vec::new();
    };
    let names = query_buffer::<u16>(DC_PAPERNAMES, 64, query).map(|b| paper_names(&b));
    let count = ids.len().min(sizes.len()).min(names.as_ref().map_or(usize::MAX, Vec::len));
    let mut seen = std::collections::HashSet::new();
    ids.into_iter()
        .zip(sizes)
        .take(count)
        .enumerate()
        .filter(|(_, (id, _))| seen.insert(*id))
        .map(|(i, (id, size))| paper_size(id, names.as_ref().map_or_else(String::new, |n| n[i].clone()), size))
        .collect()
}

fn printer_capabilities(name: &[u16], dm: &DevMode) -> PrinterCapsDto {
    let color = capability_supported(device_cap(name, dm, DC_COLORDEVICE, None));
    PrinterCapsDto {
        color,
        duplex: capability_supported(device_cap(name, dm, DC_DUPLEX, None)),
        papers: query_papers(&mut |cap, out| device_cap(name, dm, cap, out)),
        current: current_settings(dm, color),
    }
}

fn merge_devmode(dm: DevMode, merge: impl FnOnce(&DevMode) -> Option<(DevMode, i32)>) -> DevMode {
    match merge(&dm) {
        Some((out, 1)) => out,
        _ => dm,
    }
}

fn orientation_devmode<'a>(
    cache: &'a mut [Option<DevMode>; 2],
    base: &DevMode,
    landscape: bool,
    merge: impl FnOnce(&DevMode) -> Option<(DevMode, i32)>,
) -> &'a DevMode {
    cache[usize::from(landscape)].get_or_insert_with(|| {
        let mut dm = base.clone();
        dm.set_orientation(landscape);
        merge_devmode(dm, merge)
    })
}

fn enum_printers() -> Vec<String> {
    let flags = PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS;
    let (mut needed, mut returned) = (0u32, 0u32);
    // SAFETY: boyut sorgusu; ERROR_INSUFFICIENT_BUFFER beklenir, hata yok sayılır.
    let _ = unsafe { EnumPrintersW(flags, PCWSTR::null(), 4, None, &mut needed, &mut returned) };
    if needed == 0 {
        return Vec::new();
    }
    let mut buf = vec![0u64; (needed as usize).div_ceil(8)];
    // SAFETY: buf en az `needed` bayt ve 8 bayta hizalı.
    unsafe {
        let bytes = std::slice::from_raw_parts_mut(buf.as_mut_ptr().cast::<u8>(), buf.len() * 8);
        if EnumPrintersW(flags, PCWSTR::null(), 4, Some(bytes), &mut needed, &mut returned).is_err() {
            return Vec::new();
        }
        std::slice::from_raw_parts(buf.as_ptr().cast::<PRINTER_INFO_4W>(), returned as usize)
            .iter()
            .filter_map(|i| i.pPrinterName.to_string().ok())
            .collect()
    }
}

fn default_printer() -> Option<String> {
    let mut n = 0u32;
    // SAFETY: boyut sorgusu.
    let _ = unsafe { GetDefaultPrinterW(None, &mut n) };
    if n == 0 {
        return None;
    }
    let mut v = vec![0u16; n as usize];
    // SAFETY: v `n` karakter.
    let ok = unsafe { GetDefaultPrinterW(Some(PWSTR(v.as_mut_ptr())), &mut n) }.as_bool();
    ok.then(|| String::from_utf16_lossy(&v[..(n as usize).saturating_sub(1)]))
}

struct Dc(HDC);
impl Drop for Dc {
    fn drop(&mut self) {
        // SAFETY: CreateDCW'den geldi.
        let _ = unsafe { DeleteDC(self.0) };
    }
}

fn create_dc(printer: &[u16], dm: &DevMode) -> Option<Dc> {
    // SAFETY: printer sonlandırılmış; dm geçerli DEVMODE.
    let dc = unsafe { CreateDCW(w!("WINSPOOL"), PCWSTR(printer.as_ptr()), PCWSTR::null(), Some(dm.as_ptr())) };
    (!dc.is_invalid()).then_some(Dc(dc))
}

struct Caps {
    dpi_x: i32,
    dpi_y: i32,
    phys_w: i32,
    phys_h: i32,
    off_x: i32,
    off_y: i32,
    w: i32,
    h: i32,
}

fn caps(dc: HDC) -> Caps {
    // SAFETY: dc geçerli.
    let g = |i| unsafe { GetDeviceCaps(Some(dc), i) };
    Caps {
        dpi_x: g(LOGPIXELSX).max(1),
        dpi_y: g(LOGPIXELSY).max(1),
        phys_w: g(PHYSICALWIDTH),
        phys_h: g(PHYSICALHEIGHT),
        off_x: g(PHYSICALOFFSETX),
        off_y: g(PHYSICALOFFSETY),
        w: g(HORZRES),
        h: g(VERTRES),
    }
}

impl Caps {
    fn paper(&self) -> PaperPx {
        PaperPx { w: self.w, h: self.h, dpi_x: self.dpi_x as f32, dpi_y: self.dpi_y as f32 }
    }
}

/// Sayfayı (BGRA'ya çevrilmiş tampon) hedef dikdörtgene basar.
fn draw(dc: HDC, page: &pdf_core::RenderedPage, r: place::RectPx) -> bool {
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: page.width as i32,
            biHeight: -(page.height as i32), // üstten alta
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: tampon width*height*4 bayt (RenderedPage değişmezi); dc geçerli.
    let lines = unsafe {
        SetStretchBltMode(dc, HALFTONE);
        let _ = SetBrushOrgEx(dc, 0, 0, None);
        StretchDIBits(
            dc,
            r.x,
            r.y,
            r.w,
            r.h,
            0,
            0,
            page.width as i32,
            page.height as i32,
            Some(page.rgba.as_ptr().cast::<c_void>()),
            &bmi,
            DIB_RGB_COLORS,
            SRCCOPY,
        )
    };
    lines > 0
}

// ---- iş ----

/// AbortDoc, `lpszOutput` ile verilen dosyayı 0 bayt bırakır; sürücü kısa süre açık tutabilir, birkaç kez denenir.
fn remove_output(output: Option<&Path>) {
    if let Some(p) = output {
        for _ in 0..40 {
            if std::fs::remove_file(p).is_ok() || !p.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}

/// Basım işi. `output` yalnız testler ve hata ayıklama derlemesi içindir (dosyaya yönlendirir); iptal/hatada silinir.
pub fn run_job(
    worker: &DocWorker,
    saved: Option<&[u8]>,
    req: &PrintRequestDto,
    output: Option<&Path>,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u32, u32),
) -> Result<PrintResultDto, ErrorDto> {
    let info = worker.info();
    if !request_valid(req, info.page_count) {
        return Err(ErrorDto { code: "invalid_pages", page: None, draft: None, reason: None });
    }
    if req.printer.is_empty() {
        return Err(NO_PRINTER);
    }
    let name = wide(&req.printer);
    let mut dm = devmode_for(&req.printer, saved).ok_or(NO_PRINTER)?;
    if req.color.is_some() || req.duplex.is_some() || req.paper.is_some() {
        let capabilities = printer_capabilities(&name, &dm);
        apply_settings(&mut dm, &capabilities, req.color, req.duplex, req.paper);
    }
    let driver_copies = req.copies > 1 && req.copies <= i16::MAX as u16 && {
        // SAFETY: sürücü yeteneği sorgusu.
        let max = unsafe { DeviceCapabilitiesW(PCWSTR(name.as_ptr()), PCWSTR::null(), DC_COPIES, None, None) };
        max >= i32::from(req.copies)
    };
    dm.set_copies(devmode_copies(req.copies, driver_copies));
    let per_sheet = req.pages_per_sheet;
    let sheets = sheet_sequence(&req.pages, per_sheet, req.copies, driver_copies);
    let total = sheets.iter().map(Vec::len).sum::<usize>() as u32;
    let orient = Orientation::from(&req.orientation);
    let scale = Scale::from(&req.scale);
    let mut landscape = sheet_landscape(per_sheet, info.pages[sheets[0][0] as usize], orient);
    let mut orientations = [None, None];
    let initial = orientation_devmode(&mut orientations, &dm, landscape, |d| doc_props(None, &name, Some(d)));
    let dc = create_dc(&name, initial).ok_or(NO_PRINTER)?;

    let doc_name = wide(&req.job_name);
    let out_w = output.map(|p| wide(&p.to_string_lossy()));
    let di = DOCINFOW {
        cbSize: std::mem::size_of::<DOCINFOW>() as i32,
        lpszDocName: PCWSTR(doc_name.as_ptr()),
        lpszOutput: out_w.as_ref().map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr())),
        lpszDatatype: PCWSTR::null(),
        fwType: 0,
    };
    // SAFETY: dc geçerli; di ve dizgileri çağrı boyunca yaşıyor.
    if unsafe { StartDocW(dc.0, &di) } <= 0 {
        remove_output(output);
        return Err(ErrorDto { code: PRINT_FAILED, page: None, draft: None, reason: None });
    }

    let mut sent = 0u32;
    let mut cancelled = false;
    let mut error: Option<&'static str> = None;
    let mut one = |sheet: &[u32]| -> Result<(), &'static str> {
        let want = sheet_landscape(per_sheet, info.pages[sheet[0] as usize], orient);
        if want != landscape {
            let dm = orientation_devmode(&mut orientations, &dm, want, |d| doc_props(None, &name, Some(d)));
            // SAFETY: iki kâğıt arasında; ResetDCW aynı tutamağı döndürür.
            if unsafe { ResetDCW(dc.0, dm.as_ptr()) }.is_invalid() {
                return Err(PRINT_FAILED);
            }
            landscape = want;
        }
        let c = caps(dc.0);
        // SAFETY: dc geçerli.
        if unsafe { StartPage(dc.0) } <= 0 {
            return Err(PRINT_FAILED);
        }
        let mut drawn = true;
        for (slot, &idx) in sheet.iter().enumerate() {
            let size = info.pages[idx as usize];
            let (rect, area) = place_in_sheet(size, c.paper(), per_sheet, landscape, slot, scale);
            let s = render_scale(size, area, rect, render_dpi(c.dpi_x as u32));
            let mut bmp = worker.render(idx, s, u64::MAX).map_err(|_| PRINT_FAILED)?;
            rgba_to_bgra(&mut bmp.rgba);
            drawn &= draw(dc.0, &bmp, rect);
        }
        // SAFETY: dc geçerli.
        if unsafe { EndPage(dc.0) } <= 0 || !drawn {
            return Err(PRINT_FAILED);
        }
        Ok(())
    };
    for sheet in &sheets {
        if cancel.load(Ordering::SeqCst) {
            cancelled = true;
            break;
        }
        match one(sheet) {
            Ok(()) => {
                sent += sheet.len() as u32;
                progress(sent, total);
            }
            Err(e) => {
                error = Some(e);
                break;
            }
        }
    }
    // SAFETY: dc geçerli.
    if cancelled || error.is_some() {
        unsafe { AbortDoc(dc.0) };
    } else if unsafe { EndDoc(dc.0) } <= 0 {
        error = Some(PRINT_FAILED);
    }
    if cancelled || error.is_some() {
        // AbortDoc, lpszOutput ile verilen dosyayı 0 bayt bırakır.
        remove_output(output);
    }
    Ok(PrintResultDto { sent, total, cancelled, error })
}

// ---- komutlar ----

/// Saklı yazıcı ayarını sıfırlar (yazdırma ekranı her açılışta çağırır).
#[tauri::command]
pub fn list_printers(state: State<'_, PrintState>) -> PrintersDto {
    *lock(&state.saved) = None;
    PrintersDto { printers: enum_printers(), default: default_printer() }
}

/// Tamam'da DEVMODEW saklanır; Vazgeç'te `false`. Ana iş parçacığında çalışır: iletişim kutusu pencerenin sahipliğinde açılır.
#[tauri::command]
pub fn printer_settings(
    window: tauri::WebviewWindow,
    state: State<'_, PrintState>,
    printer: String,
    color: Option<ColorDto>,
    duplex: Option<DuplexDto>,
    paper: Option<u16>,
) -> Result<bool, ErrorDto> {
    // tauri'nin HWND'si başka `windows` sürümünden olabilir; ham işaretçi aynıdır.
    let hwnd = window.hwnd().map_err(|_| ErrorDto { code: PRINT_FAILED, page: None, draft: None, reason: None })?;
    let name = wide(&printer);
    let mut dm = devmode_for(&printer, state.saved_for(&printer).as_deref()).ok_or(NO_PRINTER)?;
    let paper = paper.filter(|id| {
        query_buffer::<u16>(DC_PAPERS, 1, &mut |cap, out| device_cap(&name, &dm, cap, out))
            .is_some_and(|ids| ids.contains(id))
    });
    apply_picks(&mut dm, color, duplex, paper);
    let (mut out, r) = doc_props(Some(HWND(hwnd.0)), &name, Some(&dm)).ok_or(NO_PRINTER)?;
    if r != 1 {
        return Ok(false); // IDOK değil
    }
    *lock(&state.saved) = Some((printer, out.saved_bytes()));
    Ok(true)
}

async fn blocking_query<T: Send + 'static>(query: impl FnOnce() -> Result<T, ErrorDto> + Send + 'static) -> Result<T, ErrorDto> {
    tauri::async_runtime::spawn_blocking(query).await.map_err(|_| ErrorDto { code: "internal", page: None, draft: None, reason: None })?
}

#[tauri::command]
pub async fn printer_caps(state: State<'_, PrintState>, printer: String) -> Result<PrinterCapsDto, ErrorDto> {
    let saved = state.saved_for(&printer);
    blocking_query(move || {
        let dm = devmode_for(&printer, saved.as_deref()).ok_or(NO_PRINTER)?;
        Ok(printer_capabilities(&wide(&printer), &dm))
    })
    .await
}

#[tauri::command]
pub async fn printer_paper(state: State<'_, PrintState>, printer: String, paper: Option<u16>) -> Result<PaperDto, ErrorDto> {
    let saved = state.saved_for(&printer);
    blocking_query(move || {
        let name = wide(&printer);
        let mut dm = devmode_for(&printer, saved.as_deref()).ok_or(NO_PRINTER)?;
        if let Some(id) = paper {
            let ids = query_buffer::<u16>(DC_PAPERS, 1, &mut |cap, out| device_cap(&name, &dm, cap, out));
            if ids.is_some_and(|ids| ids.contains(&id)) {
                apply_paper(&mut dm, id);
            }
        }
        let dm = merge_devmode(dm, |d| doc_props(None, &name, Some(d)));
        let dc = create_dc(&name, &dm).ok_or(NO_PRINTER)?;
        let c = caps(dc.0);
        let (kx, ky) = (72.0 / c.dpi_x as f32, 72.0 / c.dpi_y as f32);
        Ok(PaperDto {
            width_pt: c.phys_w as f32 * kx,
            height_pt: c.phys_h as f32 * ky,
            printable: RectDto { x: c.off_x as f32 * kx, y: c.off_y as f32 * ky, w: c.w as f32 * kx, h: c.h as f32 * ky },
        })
    })
    .await
}

#[cfg(debug_assertions)]
fn e2e_output() -> Option<PathBuf> {
    std::env::var_os("PDF_APP_E2E_PRINT_OUTPUT").filter(|v| !v.is_empty()).map(PathBuf::from)
}
#[cfg(not(debug_assertions))]
fn e2e_output() -> Option<PathBuf> {
    None
}

#[tauri::command]
pub async fn print_document(
    app: AppHandle,
    state: State<'_, PrintState>,
    sessions: State<'_, Sessions>,
    doc_id: u32,
    req: PrintRequestDto,
) -> Result<PrintResultDto, ErrorDto> {
    let worker = sessions.get(doc_id)?;
    // İş, arka plan iş parçacığı başlamadan kaydedilir: erken gelen cancel_print kaybolmaz.
    let (_guard, cancel) = state.begin(&app, doc_id)?;
    // Pencere iş kaydından hemen önce kapanmış olabilir.
    sessions.get(doc_id)?;
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = _guard;
        let state = app.state::<PrintState>();
        let saved = state.saved_for(&req.printer);
        let mut emit = |sent, total| {
            let _ = app.emit("print-progress", PrintProgressDto { doc_id, sent, total });
        };
        run_job(&worker, saved.as_deref(), &req, e2e_output().as_deref(), &cancel, &mut emit)
    })
    .await
    .map_err(|_| ErrorDto { code: "internal", page: None, draft: None, reason: None })?
}

/// Bir sonraki sayfadan önce `AbortDoc`.
#[tauri::command]
pub fn cancel_print(state: State<'_, PrintState>, doc_id: u32) {
    state.cancel_docs(&[doc_id]);
}

#[cfg(test)]
mod tests {
    use super::place::*;
    use super::*;
    use std::time::Instant;

    const A4: PaperPx = PaperPx { w: 2480, h: 3508, dpi_x: 300.0, dpi_y: 300.0 };
    fn pt(w: f32, h: f32) -> SizePt {
        SizePt { width: w, height: h }
    }

    fn test_caps() -> PrinterCapsDto {
        PrinterCapsDto {
            color: true,
            duplex: true,
            papers: vec![PaperSizeDto { id: 9, name: "A4".into(), width_mm: 210.0, height_mm: 297.0 }],
            current: CurrentDto { color: ColorDto::Mono, duplex: DuplexDto::Simplex, paper: None },
        }
    }

    #[test]
    fn printer_queries_run_off_the_calling_thread_and_propagate_errors() {
        let caller = std::thread::current().id();
        let worker = tauri::async_runtime::block_on(blocking_query(move || Ok(std::thread::current().id()))).unwrap();
        assert_ne!(worker, caller);
        let error = tauri::async_runtime::block_on(blocking_query::<()>(|| Err(NO_PRINTER))).unwrap_err();
        assert_eq!(error.code, "no_printer");
        let panic = tauri::async_runtime::block_on(blocking_query::<()>(|| panic!("driver panic"))).unwrap_err();
        assert_eq!(panic.code, "internal");
    }

    #[test]
    fn paper_id_clears_form_name_and_custom_dimensions() {
        let mut dm = DevMode::zeroed(std::mem::size_of::<DEVMODEW>());
        let h = dm.header_mut();
        h.dmFields = DM_FORMNAME | DM_PAPERLENGTH | DM_PAPERWIDTH;
        h.dmFormName.fill(65);
        h.Anonymous1.Anonymous1.dmPaperLength = 1234;
        h.Anonymous1.Anonymous1.dmPaperWidth = 567;
        apply_settings(&mut dm, &test_caps(), None, None, Some(9));
        assert_eq!(dm.header().dmFields, DM_PAPERSIZE);
        assert_eq!(dm.header().dmFormName, [0; 32]);
        let p = unsafe { dm.header().Anonymous1.Anonymous1 };
        assert_eq!((p.dmPaperSize, p.dmPaperLength, p.dmPaperWidth), (9, 0, 0));
    }

    #[test]
    fn missing_color_and_duplex_fields_use_device_defaults() {
        let mut dm = DevMode::zeroed(std::mem::size_of::<DEVMODEW>());
        dm.header_mut().dmColor = DMCOLOR_MONOCHROME;
        dm.header_mut().dmDuplex = DMDUP_HORIZONTAL;
        assert_eq!(current_settings(&dm, true).color, ColorDto::Color);
        assert_eq!(current_settings(&dm, false).color, ColorDto::Mono);
        assert_eq!(current_settings(&dm, true).duplex, DuplexDto::Simplex);
        dm.header_mut().dmFields = DM_COLOR | DM_DUPLEX;
        assert_eq!(current_settings(&dm, true).color, ColorDto::Mono);
        assert_eq!(current_settings(&dm, true).duplex, DuplexDto::Short);
    }

    #[test]
    fn capability_failure_remains_selectable_and_writable() {
        for (result, supported) in [(-1, true), (0, false), (1, true)] {
            let mut c = test_caps();
            c.color = capability_supported(result);
            c.duplex = capability_supported(result);
            assert_eq!((c.color, c.duplex), (supported, supported));
            let mut dm = DevMode::zeroed(std::mem::size_of::<DEVMODEW>());
            apply_settings(&mut dm, &c, Some(ColorDto::Color), Some(DuplexDto::Long), None);
            assert_eq!(dm.header().dmFields.contains(DM_COLOR | DM_DUPLEX), supported);
        }
    }

    #[test]
    fn driver_merge_caches_each_orientation_after_settings_and_copies() {
        let mut base = DevMode::zeroed(std::mem::size_of::<DEVMODEW>() + 8);
        apply_settings(&mut base, &test_caps(), Some(ColorDto::Color), Some(DuplexDto::Long), Some(9));
        base.set_copies(3);
        let mut cache = [None, None];
        let mut calls = 0;
        for landscape in [false, false, true, false, true] {
            let dm = orientation_devmode(&mut cache, &base, landscape, |dm| {
                calls += 1;
                assert_eq!(dm.header().dmColor, DMCOLOR_COLOR);
                assert_eq!(dm.header().dmDuplex, DMDUP_VERTICAL);
                let p = unsafe { dm.header().Anonymous1.Anonymous1 };
                assert_eq!((p.dmPaperSize, p.dmCopies), (9, 3));
                let mut out = dm.clone();
                *out.as_bytes_mut().last_mut().unwrap() = 42;
                Some((out, 1))
            });
            assert_eq!(*dm.0.last().unwrap() >> 56, 42);
            assert_eq!(unsafe { dm.header().Anonymous1.Anonymous1.dmOrientation }, if landscape { 2 } else { 1 });
        }
        assert_eq!(calls, 2);
    }

    #[test]
    fn failed_driver_merge_preserves_edited_devmode() {
        for status in [None, Some(0), Some(-1)] {
            let mut dm = DevMode::zeroed(std::mem::size_of::<DEVMODEW>());
            dm.set_copies(7);
            let merged = merge_devmode(dm, |_| status.map(|r| (DevMode::zeroed(std::mem::size_of::<DEVMODEW>()), r)));
            assert_eq!(unsafe { merged.header().Anonymous1.Anonymous1.dmCopies }, 7);
        }
    }

    #[test]
    fn paper_query_uses_slack_minimum_counts_and_keeps_first_duplicate() {
        let mut names = vec![0u16; 4 * 64];
        names[0] = 65;
        names[64] = 66;
        names[128] = 67;
        names[192] = 68;
        let papers = query_papers(&mut |cap, out| {
            if let Some(out) = out {
                // SAFETY: query_papers allocates queried counts plus 16 entries.
                unsafe {
                    if cap == DC_PAPERS {
                        for (i, id) in [9u16, 9, 11, 12].into_iter().enumerate() {
                            *out.0.add(i) = id;
                        }
                        *out.0.add(17) = 0;
                        return 4;
                    }
                    if cap == DC_PAPERNAMES {
                        std::ptr::copy_nonoverlapping(names.as_ptr(), out.0, names.len());
                        return 4;
                    }
                    if cap == DC_PAPERSIZE {
                        for i in 0..3 {
                            *out.0.cast::<POINT>().add(i) = POINT { x: 2100, y: 2970 };
                        }
                        return 3;
                    }
                }
            }
            2
        });
        assert_eq!(papers.iter().map(|p| (p.id, p.name.as_str())).collect::<Vec<_>>(), [(9, "A"), (11, "C")]);
        assert_eq!((papers[0].width_mm, papers[0].height_mm), (210.0, 297.0));
    }

    #[test]
    fn paper_query_keeps_sizes_when_names_fail() {
        for (fail_on_fill, result) in [(false, -1), (true, -1), (true, 0)] {
            let papers = query_papers(&mut |cap, out| {
                if cap == DC_PAPERNAMES {
                    return if out.is_some() || !fail_on_fill { result } else { 1 };
                }
                if let Some(out) = out {
                    // SAFETY: buffers allocated by query_papers.
                    unsafe {
                        if cap == DC_PAPERS {
                            *out.0 = 9;
                        } else {
                            *out.0.cast::<POINT>() = POINT { x: 2100, y: 2970 };
                        }
                    }
                }
                1
            });
            assert_eq!(papers.len(), 1);
            assert_eq!((papers[0].id, papers[0].name.as_str()), (9, ""));
            assert_eq!((papers[0].width_mm, papers[0].height_mm), (210.0, 297.0));
        }
    }

    #[test]
    fn zero_fill_is_unavailable_only_for_paper_names() {
        for cap in [DC_PAPERS, DC_PAPERSIZE, DC_PAPERNAMES] {
            let buffer = query_buffer::<u16>(cap, 1, &mut |_, out| if out.is_some() { 0 } else { 1 });
            if cap == DC_PAPERNAMES {
                assert!(buffer.is_none());
            } else {
                assert_eq!(buffer, Some(Vec::new()));
            }
        }
    }

    #[test]
    fn dialog_picks_apply_without_color_or_duplex_capabilities() {
        let mut dm = DevMode::zeroed(std::mem::size_of::<DEVMODEW>());
        apply_picks(&mut dm, Some(ColorDto::Color), Some(DuplexDto::Long), None);
        assert_eq!(dm.header().dmColor, DMCOLOR_COLOR);
        assert_eq!(dm.header().dmDuplex, DMDUP_VERTICAL);
        assert_eq!(dm.header().dmFields, DM_COLOR | DM_DUPLEX);
        apply_picks(&mut dm, Some(ColorDto::Mono), Some(DuplexDto::Short), Some(11));
        assert_eq!(dm.header().dmColor, DMCOLOR_MONOCHROME);
        assert_eq!(dm.header().dmDuplex, DMDUP_HORIZONTAL);
        assert_eq!(unsafe { dm.header().Anonymous1.Anonymous1.dmPaperSize }, 11);
        assert_eq!(dm.header().dmFields, DM_COLOR | DM_DUPLEX | DM_PAPERSIZE);
        let before = dm.as_bytes_mut().to_vec();
        apply_picks(&mut dm, None, None, None);
        assert_eq!(dm.as_bytes_mut(), before);
    }

    #[test]
    fn paper_id_lookup_only_queries_paper_ids() {
        let ids = query_buffer::<u16>(DC_PAPERS, 1, &mut |cap, out| {
            assert_eq!(cap, DC_PAPERS);
            if let Some(out) = out {
                // SAFETY: query_buffer allocated at least one u16.
                unsafe {
                    *out.0 = 11;
                }
            }
            1
        })
        .unwrap();
        assert!(ids.contains(&11));
        assert!(!ids.contains(&9));
    }

    #[test]
    fn devmode_applies_color_duplex_paper() {
        let mut dm = DevMode::zeroed(std::mem::size_of::<DEVMODEW>());
        for (color, duplex, expected_color, expected_duplex) in [
            (ColorDto::Color, DuplexDto::Long, DMCOLOR_COLOR, DMDUP_VERTICAL),
            (ColorDto::Mono, DuplexDto::Short, DMCOLOR_MONOCHROME, DMDUP_HORIZONTAL),
            (ColorDto::Color, DuplexDto::Simplex, DMCOLOR_COLOR, DMDUP_SIMPLEX),
        ] {
            apply_settings(&mut dm, &test_caps(), Some(color), Some(duplex), Some(9));
            assert_eq!(dm.header().dmColor, expected_color);
            assert_eq!(dm.header().dmDuplex, expected_duplex);
            assert_eq!(unsafe { dm.header().Anonymous1.Anonymous1.dmPaperSize }, 9);
            assert_eq!(dm.header().dmFields, DM_COLOR | DM_DUPLEX | DM_PAPERSIZE);
        }
        let current = current_settings(&dm, true);
        assert_eq!(current.color, ColorDto::Color);
        assert_eq!(current.duplex, DuplexDto::Simplex);
        assert_eq!(current.paper, Some(9));
    }

    #[test]
    fn unsupported_settings_left_untouched() {
        let mut dm = DevMode::zeroed(std::mem::size_of::<DEVMODEW>());
        dm.header_mut().dmColor = DMCOLOR_MONOCHROME;
        dm.header_mut().dmDuplex = DMDUP_SIMPLEX;
        dm.header_mut().Anonymous1.Anonymous1.dmPaperSize = 9;
        let before = dm.as_bytes_mut().to_vec();
        let mut caps = test_caps();
        caps.color = false;
        caps.duplex = false;
        apply_settings(&mut dm, &caps, Some(ColorDto::Color), Some(DuplexDto::Long), Some(999));
        assert_eq!(dm.as_bytes_mut(), before);
    }

    #[test]
    fn omitted_settings_keep_devmode_values() {
        let req: PrintRequestDto = serde_json::from_value(serde_json::json!({
            "printer": "P", "copies": 1, "pages": [0], "orientation": "auto", "scale": "fit", "jobName": "a.pdf"
        }))
        .unwrap();
        assert!(req.color.is_none() && req.duplex.is_none() && req.paper.is_none());
        let mut dm = DevMode::zeroed(std::mem::size_of::<DEVMODEW>() + 16);
        dm.header_mut().dmSize = std::mem::size_of::<DEVMODEW>() as u16;
        dm.header_mut().dmDriverExtra = 16;
        apply_settings(&mut dm, &test_caps(), Some(ColorDto::Color), Some(DuplexDto::Short), Some(9));
        let saved = dm.saved_bytes();
        let mut restored = devmode_for("P", Some(&saved)).unwrap();
        apply_settings(&mut restored, &test_caps(), req.color, req.duplex, req.paper);
        assert_eq!(restored.saved_bytes(), saved);
    }

    #[test]
    fn paper_names_parsed_from_fixed_width_buffer() {
        let mut names = vec![0u16; 192];
        names[..7].copy_from_slice(&"A4   \0X".encode_utf16().collect::<Vec<_>>());
        names[64..128].fill(b'B' as u16);
        names[128..].fill(b' ' as u16);
        assert_eq!(paper_names(&names), vec!["A4".to_string(), "B".repeat(64), String::new()]);
    }

    #[test]
    fn paper_size_tenths_mm_to_mm() {
        let p = paper_size(9, "A4".into(), POINT { x: 2100, y: 2970 });
        assert_eq!((p.id, p.width_mm, p.height_mm), (9, 210.0, 297.0));
        let p = paper_size(1, "Letter".into(), POINT { x: 2159, y: 2794 });
        assert_eq!((p.width_mm, p.height_mm), (215.9, 279.4));
    }

    #[test]
    fn fit_centers_and_keeps_aspect() {
        // 100x100 pt kare: genişlikle sınırlı, dikeyde ortalanır.
        let r = place(pt(100.0, 100.0), A4, Scale::Fit);
        assert_eq!((r.w, r.h), (2480, 2480));
        assert_eq!(r.x, 0);
        assert_eq!(r.y, (3508 - 2480) / 2);
        // A4 sayfa tam oturur.
        let r = place(pt(595.0, 842.0), A4, Scale::Fit);
        assert!(r.x.abs() <= 2 && r.y.abs() <= 2 && (r.w - 2480).abs() <= 8 && (r.h - 3508).abs() <= 8);
    }

    #[test]
    fn actual_size_starts_top_left_and_clips() {
        let r = place(pt(72.0, 144.0), A4, Scale::Actual);
        assert_eq!(r, RectPx { x: 0, y: 0, w: 300, h: 600 });
        // Taşan sayfa küçültülmez; sağa/alta taşar (GDI keser).
        let r = place(pt(1000.0, 1000.0), A4, Scale::Actual);
        assert_eq!((r.x, r.y, r.w, r.h), (0, 0, 4167, 4167));
    }

    #[test]
    fn percent_scales_from_top_left() {
        let r = place(pt(72.0, 144.0), A4, Scale::Percent(50));
        assert_eq!(r, RectPx { x: 0, y: 0, w: 150, h: 300 });
    }

    #[test]
    fn render_scale_matches_paper_resolution() {
        let bmp_px = |p: SizePt, sc, s: f32| (p.width * s, p.height * s, place(p, A4, sc));
        // A4 sayfa A4 kâğıtta Fit: 300 dpi.
        let p = pt(595.0, 842.0);
        let s = render_scale(p, A4, place(p, A4, Scale::Fit), 300);
        assert!((s - 300.0 / 72.0).abs() < 0.01, "{s}");
        // Küçük sayfa Fit ile büyür: kâğıtta yine 300 dpi.
        let p = pt(100.0, 100.0);
        let s = render_scale(p, A4, place(p, A4, Scale::Fit), 300);
        let (w, _, r) = bmp_px(p, Scale::Fit, s);
        assert!((w - r.w as f32).abs() < 1.0 && s > 300.0 / 72.0 * 5.0);
        // Afiş Fit: bitmap kâğıt pikselini aşmaz.
        let p = pt(14400.0, 14400.0);
        let s = render_scale(p, A4, place(p, A4, Scale::Fit), 300);
        assert!(f64::from(p.width * s) * f64::from(p.height * s) <= f64::from(A4.w) * f64::from(A4.h) * 1.001);
        // Afiş Actual: kırpılır, bitmap yine kâğıt alanını aşmaz.
        let s = render_scale(p, A4, place(p, A4, Scale::Actual), 300);
        assert!(f64::from(p.width * s) * f64::from(p.height * s) <= f64::from(A4.w) * f64::from(A4.h) * 1.001);
        // Yazıcı 600 dpi: yine 300 dpi çizilir (kâğıt pikseli iki katı).
        let a4_600 = PaperPx { w: 4960, h: 7016, dpi_x: 600.0, dpi_y: 600.0 };
        let p = pt(595.0, 842.0);
        let s = render_scale(p, a4_600, place(p, a4_600, Scale::Fit), 300);
        assert!((s - 300.0 / 72.0).abs() < 0.01, "{s}");
    }

    #[test]
    fn auto_orientation_landscape_for_wide_page() {
        assert!(landscape_for(pt(842.0, 595.0), Orientation::Auto));
        assert!(landscape_for(pt(10.0, 20.0), Orientation::Landscape));
        assert!(!landscape_for(pt(842.0, 595.0), Orientation::Portrait));
    }

    #[test]
    fn auto_orientation_portrait_for_tall_page() {
        assert!(!landscape_for(pt(595.0, 842.0), Orientation::Auto));
        assert!(!landscape_for(pt(500.0, 500.0), Orientation::Auto));
    }

    #[test]
    fn dpi_capped_at_300() {
        assert_eq!(render_dpi(600), PRINT_DPI_MAX);
        assert_eq!(render_dpi(1200), 300);
        assert_eq!(render_dpi(150), 150);
    }

    #[test]
    fn rgba_to_bgra_in_place() {
        let mut b = [1u8, 2, 3, 255, 10, 20, 30, 255];
        rgba_to_bgra(&mut b);
        assert_eq!(b, [3, 2, 1, 255, 30, 20, 10, 255]);
    }

    #[test]
    fn copies_fallback_repeats_pages_in_order() {
        let flat = |v: Vec<Vec<u32>>| v.concat();
        assert_eq!(flat(sheet_sequence(&[4, 1, 2], 1, 2, false)), vec![4, 1, 2, 4, 1, 2]);
        assert_eq!(flat(sheet_sequence(&[4, 1, 2], 1, 3, true)), vec![4, 1, 2]);
        assert_eq!(sheet_sequence(&[0], 1, 1, false), vec![vec![0]]);
    }

    #[test]
    fn sheets_group_pages_and_repeat_collated() {
        assert_eq!(sheet_sequence(&[4, 1, 2, 7, 8], 4, 2, false), vec![vec![4, 1, 2, 7], vec![8], vec![4, 1, 2, 7], vec![8]]);
        assert_eq!(sheet_sequence(&[4, 1, 2, 7, 8], 4, 3, true), vec![vec![4, 1, 2, 7], vec![8]]);
        assert_eq!(sheet_sequence(&[0, 1, 2], 2, 1, false), vec![vec![0, 1], vec![2]]);
    }

    /// Aynı tablo `src/print/print.test.ts` içinde de sınanır (72 dpi: piksel = pt).
    const SHEET_PX: PaperPx = PaperPx { w: 596, h: 840, dpi_x: 72.0, dpi_y: 72.0 };
    const SHEET_LAND: PaperPx = PaperPx { w: 840, h: 596, dpi_x: 72.0, dpi_y: 72.0 };
    fn cells(paper: PaperPx, n: u8, landscape: bool) -> Vec<[i32; 4]> {
        nup_cells(paper, n, landscape).iter().map(|r| [r.x, r.y, r.w, r.h]).collect()
    }

    #[test]
    fn nup_grid_by_count_and_orientation() {
        assert_eq!([2, 4].map(|n| nup_grid(n, false)), [(2, 1), (2, 2)]);
        assert_eq!([2, 4].map(|n| nup_grid(n, true)), [(2, 1), (2, 2)]);
        assert_eq!((nup_grid(6, true), nup_grid(6, false)), ((3, 2), (2, 3)));
        assert_eq!(nup_grid(1, false), (1, 1));
    }

    #[test]
    fn nup_cells_split_the_area_with_a_fixed_gap() {
        assert_eq!(cells(SHEET_PX, 2, false), [[0, 0, 295, 840], [301, 0, 295, 840]]);
        assert_eq!(cells(SHEET_PX, 4, false), [[0, 0, 295, 417], [301, 0, 295, 417], [0, 423, 295, 417], [301, 423, 295, 417]]);
        assert_eq!(cells(SHEET_PX, 6, false), [[0, 0, 295, 276], [301, 0, 295, 276], [0, 282, 295, 276], [301, 282, 295, 276], [0, 564, 295, 276], [301, 564, 295, 276]]);
        assert_eq!(cells(SHEET_LAND, 6, true), [[0, 0, 276, 295], [282, 0, 276, 295], [564, 0, 276, 295], [0, 301, 276, 295], [282, 301, 276, 295], [564, 301, 276, 295]]);
        assert_eq!(cells(SHEET_LAND, 2, true), [[0, 0, 417, 596], [423, 0, 417, 596]]);
    }

    #[test]
    fn nup_gap_scales_with_resolution() {
        let c = nup_cells(PaperPx { w: 2480, h: 3508, dpi_x: 300.0, dpi_y: 300.0 }, 4, false);
        assert_eq!((c[1].x - c[0].w, c[2].y - c[0].h), (25, 25));
    }

    #[test]
    fn page_fits_and_centres_in_its_cell() {
        // 2 sayfa dikey kâğıtta: bölme dar ve uzun, sayfa genişliğe oturur, bölmenin üstünde durur, alt yarı boş kalır.
        let (r, area) = place_in_sheet(pt(295.0, 420.0), SHEET_PX, 2, false, 1, Scale::Actual);
        assert_eq!(r, RectPx { x: 301, y: 0, w: 295, h: 420 });
        // Dar sayfa bölmede yatayda ortalanır.
        let (r, _) = place_in_sheet(pt(99.0, 840.0), SHEET_PX, 2, false, 0, Scale::Fit);
        assert_eq!(r, RectPx { x: 98, y: 0, w: 99, h: 840 });
        assert_eq!((area.w, area.h), (295, 840));
        // Kâğıt başına 1: ölçek geçerli.
        let (r, area) = place_in_sheet(pt(100.0, 100.0), SHEET_PX, 1, false, 0, Scale::Percent(50));
        assert_eq!((r, area), (RectPx { x: 0, y: 0, w: 50, h: 50 }, SHEET_PX));
    }

    #[test]
    fn sheet_orientation_rule() {
        let (tall, wide) = (pt(595.0, 842.0), pt(842.0, 595.0));
        assert!(sheet_landscape(1, wide, Orientation::Auto) && !sheet_landscape(1, tall, Orientation::Auto));
        assert!(sheet_landscape(2, tall, Orientation::Auto) && sheet_landscape(6, tall, Orientation::Auto));
        assert!(!sheet_landscape(4, wide, Orientation::Auto));
        assert!(!sheet_landscape(2, wide, Orientation::Portrait) && sheet_landscape(4, tall, Orientation::Landscape));
    }

    #[test]
    fn copies_setting_is_explicit() {
        assert_eq!(devmode_copies(3, true), 3);
        assert_eq!(devmode_copies(3, false), 1);
        assert_eq!(devmode_copies(1, false), 1);
    }

    #[test]
    fn devmode_size_is_validated() {
        assert!(DevMode::from_bytes(&[0u8; 10]).is_none());
        // tutarsız dmSize/dmDriverExtra tampon sınırını aşmaz
        let mut d = DevMode::zeroed(std::mem::size_of::<DEVMODEW>());
        d.header_mut().dmSize = 60000;
        d.header_mut().dmDriverExtra = 60000;
        assert!(d.saved_bytes().len() <= std::mem::size_of::<DEVMODEW>().div_ceil(8) * 8);
    }

    #[test]
    fn percent_zero_is_invalid() {
        let mk = |scale, pages: Vec<u32>, copies| PrintRequestDto {
            printer: "P".into(),
            copies,
            pages,
            orientation: OrientationDto::Auto,
            color: None,
            duplex: None,
            paper: None,
            scale,
            pages_per_sheet: 1,
            job_name: "a.pdf".into(),
        };
        assert!(request_valid(&mk(ScaleDto::Percent(50), vec![0], 1), 1));
        assert!(!request_valid(&mk(ScaleDto::Percent(0), vec![0], 1), 1));
        assert!(!request_valid(&mk(ScaleDto::Fit, vec![1], 1), 1));
        assert!(!request_valid(&mk(ScaleDto::Fit, vec![], 1), 1));
        assert!(!request_valid(&mk(ScaleDto::Fit, vec![0], 0), 1));
        for (n, ok) in [(1, true), (2, true), (3, false), (4, true), (5, false), (6, true), (0, false), (8, false)] {
            let mut r = mk(ScaleDto::Fit, vec![0], 1);
            r.pages_per_sheet = n;
            assert_eq!(request_valid(&r, 1), ok, "{n}");
        }
    }

    #[test]
    fn pages_per_sheet_defaults_to_one() {
        let json = |extra: serde_json::Value| {
            let mut v = serde_json::json!({ "printer": "P", "copies": 1, "pages": [0], "orientation": "auto", "scale": "fit", "jobName": "a.pdf" });
            v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            serde_json::from_value::<PrintRequestDto>(v).unwrap().pages_per_sheet
        };
        assert_eq!(json(serde_json::json!({})), 1);
        assert_eq!(json(serde_json::json!({ "pagesPerSheet": 4 })), 4);
    }

    // ---- Gerçek yazıcıya ("Microsoft Print to PDF") yönelik ölçümler: cargo test -p app print -j 2 -- --ignored --nocapture ----

    const MS_PDF: &str = "Microsoft Print to PDF";

    #[repr(C)]
    struct Pmc {
        cb: u32,
        page_faults: u32,
        peak: usize,
        working_set: usize,
        rest: [usize; 6],
    }
    extern "system" {
        fn K32GetProcessMemoryInfo(h: *mut c_void, p: *mut Pmc, cb: u32) -> i32;
    }
    fn mem_info() -> Pmc {
        let mut p = Pmc { cb: std::mem::size_of::<Pmc>() as u32, page_faults: 0, peak: 0, working_set: 0, rest: [0; 6] };
        // SAFETY: -1 kendi işlemimizin sahte tutamağı.
        unsafe { K32GetProcessMemoryInfo(-1isize as *mut c_void, &mut p, p.cb) };
        p
    }
    fn working_set_mb() -> f64 {
        mem_info().working_set as f64 / 1048576.0
    }
    /// İşlem ömrünün en yüksek çalışma kümesi (yalnız bu test dosyasının önceki testleri daha yüksekse yanıltır; testler tek tek çalıştırılır).
    fn peak_working_set_mb() -> f64 {
        mem_info().peak as f64 / 1048576.0
    }
    fn require_printer() {
        assert!(enum_printers().iter().any(|p| p == MS_PDF), "'{MS_PDF}' yazıcısı yüklü değil; bu ölçüm onsuz çalışmaz");
    }
    fn fixture(rel: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures").join(rel)
    }
    fn out_file(name: &str) -> PathBuf {
        let d = crate::testtmp::dir("print");
        std::fs::create_dir_all(&d).unwrap();
        d.join(name)
    }
    fn request(pages: Vec<u32>) -> PrintRequestDto {
        PrintRequestDto {
            printer: MS_PDF.into(),
            copies: 1,
            pages,
            orientation: OrientationDto::Auto,
            color: None,
            duplex: None,
            paper: None,
            scale: ScaleDto::Fit,
            pages_per_sheet: 1,
            job_name: "test.pdf".into(),
        }
    }
    fn pages_of(p: &Path) -> u32 {
        DocWorker::spawn(p.to_path_buf(), None).unwrap().info().page_count
    }

    #[test]
    #[ignore]
    fn print_long_pdf_to_microsoft_print_to_pdf() {
        require_printer();
        let w = DocWorker::spawn(fixture("generated/long.pdf"), None).unwrap();
        let out = out_file("long-out.pdf");
        let base = working_set_mb();
        let mut peak = base;
        let mut at50 = 0.0;
        let t = Instant::now();
        let r = run_job(&w, None, &request((0..300).collect()), Some(&out), &AtomicBool::new(false), &mut |sent, _| {
            let m = working_set_mb();
            peak = peak.max(m);
            if sent == 50 {
                at50 = m;
            }
        })
        .unwrap();
        let secs = t.elapsed().as_secs_f64();
        let last = working_set_mb();
        println!(
            "long.pdf: {} sayfa, {secs:.1} sn, {:.3} sn/sayfa; bellek {base:.1} / {at50:.1} (50. sayfa) / {peak:.1} (en yüksek) / {last:.1} (son) MB",
            r.sent,
            secs / 300.0
        );
        assert_eq!((r.sent, r.total, r.cancelled, r.error), (300, 300, false, None));
        assert!(secs / 300.0 < 1.0, "sayfa başına {:.3} sn", secs / 300.0);
        assert!(peak - base <= 150.0, "bellek artışı {:.1} MB", peak - base);
        assert_eq!(pages_of(&out), 300);
    }

    /// Çıktıyı incelemek için: `PDF_APP_NUP_KEEP` bir klasörse çıktı oraya kopyalanır.
    fn keep(out: &Path, name: &str) {
        if let Some(d) = std::env::var_os("PDF_APP_NUP_KEEP") {
            std::fs::copy(out, PathBuf::from(d).join(name)).unwrap();
        }
    }

    #[test]
    #[ignore]
    fn print_pages_per_sheet_to_microsoft_print_to_pdf() {
        require_printer();
        let w = DocWorker::spawn(fixture("generated/long.pdf"), None).unwrap();
        for (name, n, orientation, copies, sheets) in [
            ("four-up.pdf", 4, OrientationDto::Auto, 1, 3),
            ("two-up-portrait.pdf", 2, OrientationDto::Portrait, 1, 5),
            ("two-up-auto.pdf", 2, OrientationDto::Auto, 1, 5),
            ("six-up.pdf", 6, OrientationDto::Auto, 1, 2),
            ("four-up-2-copies.pdf", 4, OrientationDto::Auto, 2, 6),
        ] {
            let out = out_file(name);
            let mut req = request((0..10).collect());
            (req.pages_per_sheet, req.orientation, req.copies) = (n, orientation, copies);
            let r = run_job(&w, None, &req, Some(&out), &AtomicBool::new(false), &mut |_, _| {}).unwrap();
            assert_eq!((r.sent, r.total, r.cancelled, r.error), (10 * u32::from(copies), 10 * u32::from(copies), false, None), "{name}");
            assert_eq!(pages_of(&out), sheets, "{name}");
            keep(&out, name);
        }
    }

    #[test]
    #[ignore]
    fn print_long_pdf_four_up_to_microsoft_print_to_pdf() {
        require_printer();
        let w = DocWorker::spawn(fixture("generated/long.pdf"), None).unwrap();
        let out = out_file("long-4up.pdf");
        let base = working_set_mb();
        let mut peak = base;
        let t = Instant::now();
        let mut req = request((0..300).collect());
        req.pages_per_sheet = 4;
        let r = run_job(&w, None, &req, Some(&out), &AtomicBool::new(false), &mut |_, _| peak = peak.max(working_set_mb())).unwrap();
        let secs = t.elapsed().as_secs_f64();
        println!("long.pdf 4'lü: {} sayfa, 75 kâğıt, {secs:.1} sn, {:.3} sn/kâğıt; bellek {base:.1} -> {peak:.1} (en yüksek) MB", r.sent, secs / 75.0);
        assert_eq!((r.sent, r.total, r.cancelled, r.error), (300, 300, false, None));
        assert!(secs / 75.0 < 4.0, "kâğıt başına {:.3} sn", secs / 75.0);
        assert!(peak - base <= 150.0, "bellek artışı {:.1} MB", peak - base);
        assert_eq!(pages_of(&out), 75);
        keep(&out, "long-4up.pdf");
    }

    #[test]
    #[ignore]
    fn poster_page_is_downscaled_not_failed() {
        require_printer();
        let w = DocWorker::spawn(fixture("poster.pdf"), None).unwrap();
        let out = out_file("poster-out.pdf");
        let base = working_set_mb();
        let r = run_job(&w, None, &request(vec![0]), Some(&out), &AtomicBool::new(false), &mut |_, _| {}).unwrap();
        let peak = peak_working_set_mb();
        println!("poster: bellek {base:.1} -> en yüksek {peak:.1} MB");
        assert_eq!((r.sent, r.total, r.cancelled, r.error), (1, 1, false, None));
        assert!(peak - base <= 150.0, "bellek artışı {:.1} MB", peak - base);
        assert_eq!(pages_of(&out), 1);
    }

    #[test]
    #[ignore]
    fn cancel_stops_before_next_page() {
        require_printer();
        let w = DocWorker::spawn(fixture("generated/long.pdf"), None).unwrap();
        let out = out_file("cancel-out.pdf");
        let cancel = AtomicBool::new(false);
        let r = run_job(&w, None, &request((0..20).collect()), Some(&out), &cancel, &mut |sent, _| {
            if sent == 5 {
                cancel.store(true, Ordering::SeqCst);
            }
        })
        .unwrap();
        assert!(r.cancelled && r.sent == 5 && r.error.is_none());
        assert!(!out.exists(), "iptal edilen işin çıktı dosyası silinmeliydi");
    }
}
