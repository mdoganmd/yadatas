//! MuPDF yapılandırılmış metninden (stext) ara model: metin, tablo ve resim blokları.
use super::layout::{self, Lines, VectorRect};
use super::model::{Block, Line, PageModel, Span};
use crate::image_tools::MAX_PIXELS;
use crate::CoreError;
use mupdf::text_page::TextBlockType;
use mupdf::{ColorParams, Colorspace, Device, Image, ImageFormat, Matrix, Pixmap, Quad, Rect, TextBlock, TextCharFlags, TextLine, TextPageFlags};
use std::path::{Path, PathBuf};

/// Her iki kenarı bundan kısa resim süs sayılır, atlanır (pt).
const MIN_IMAGE_PT: f32 = 24.;
const JPEG_QUALITY: u8 = 90;

fn fail<E>(_: E) -> CoreError {
    CoreError::Internal("markdown export failed".into())
}

/// Resimleri pikselden `resim-NNN.png/.jpg` olarak klasöre yazar; numara belgeler boyunca sürer.
pub(crate) struct ImageSink {
    dir: PathBuf,
    count: u32,
    /// Yazılamayan (çözme/çizme/boyut) resim sayısı; yazma hataları üste çıkar, burada sayılmaz.
    failed: u32,
    /// Açıkken sayfa resimleri hiç yazılmaz (tanınmış taramanın ya da sayfa resmi alınan sayfanın gömülü resmi).
    skip: bool,
    /// Aynı piksel içeriği (boyut + özet) bir kez yazılır; her kullanım aynı dosyaya bağlanır.
    written: std::collections::HashMap<(u32, u32, [u8; 16]), String>,
}

impl ImageSink {
    pub(crate) fn new(dir: &Path) -> Self {
        Self { dir: dir.to_owned(), count: 0, failed: 0, skip: false, written: std::collections::HashMap::new() }
    }

    pub(crate) fn failed(&self) -> u32 {
        self.failed
    }

    pub(crate) fn set_skip(&mut self, skip: bool) {
        self.skip = skip;
    }

    /// Sayfanın tamamını 150 dpi JPEG olarak yazar; boyut sınırını aşarsa ya da çizilemezse sayılır ve `None` döner.
    pub(crate) fn write_page(&mut self, page: &mupdf::Page) -> Result<Option<String>, CoreError> {
        let rendered = (|| {
            let bounds = page.bounds().map_err(fail)?;
            let scale = 150. / 72.;
            let ctm = Matrix::new(scale, 0., 0., scale, -bounds.x0 * scale, -bounds.y0 * scale);
            // MuPDF kutuyu tam sayıya yuvarlar; sınır ayrılacak gerçek (yuvarlanmış) boyuta uygulanır.
            let device = bounds.transform(&ctm).round();
            if i64::from(device.x1 - device.x0) * i64::from(device.y1 - device.y0) > MAX_PIXELS as i64 {
                return Err(CoreError::ImageInvalid);
            }
            page.to_pixmap(&ctm, &Colorspace::device_rgb(), false, true).map_err(|_| CoreError::ImageInvalid)
        })();
        match rendered {
            Ok(rgb) => self.save(&rgb, Some(&rgb)).map(Some),
            Err(CoreError::ImageInvalid) => {
                self.failed += 1;
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    #[cfg(test)]
    pub(crate) fn count(&self) -> u32 {
        self.count
    }

    /// Resmi ekranda göründüğü yönde yazar: saydamlık (yumuşak maske, alfa) varsa PNG, yoksa JPEG q90; JPEG baytları aktarılmaz.
    /// Çözme/çizme hatası `ImageInvalid` (çağıran atlar); klasör ve dosya yazma hataları olduğu gibi döner.
    fn write(&mut self, image: &Image, ctm: &Matrix) -> Result<String, CoreError> {
        let pixmap = oriented_rgba(image, ctm)?;
        let key = (pixmap.width(), pixmap.height(), *pixmap.digest().map_err(|_| CoreError::ImageInvalid)?.as_bytes());
        if let Some(name) = self.written.get(&key) {
            return Ok(name.clone());
        }
        let opaque = opaque_rgb(&pixmap)?;
        let name = self.save(&pixmap, opaque.as_ref())?;
        self.written.insert(key, name.clone());
        Ok(name)
    }

    /// `jpeg` varsa JPEG, yoksa `png` PNG olarak sıradaki adla yazar.
    fn save(&mut self, png: &Pixmap, jpeg: Option<&Pixmap>) -> Result<String, CoreError> {
        std::fs::create_dir_all(&self.dir).map_err(|e| crate::file_io_error(&e))?;
        let name = format!("resim-{:03}.{}", self.count + 1, if jpeg.is_some() { "jpg" } else { "png" });
        let path = self.dir.join(&name);
        let mut file = std::fs::File::create(&path).map_err(|e| crate::file_io_error(&e))?;
        let written = match jpeg {
            Some(rgb) => rgb.write_jpeg(&mut file, JPEG_QUALITY),
            None => png.write_to(&mut file, ImageFormat::PNG).map(|_| ()),
        };
        if let Err(error) = written {
            drop(file);
            let _ = std::fs::remove_file(&path);
            return Err(fail(error));
        }
        self.count += 1;
        Ok(name)
    }
}

/// Yönlendirme. stext dönüşümü kaynağın sol üstünü (0,0), x ekseni (a,b), aşağı ekseni (c,d) alır.
/// shortcut: yalnız 90° katları ve aynalar; eğik yerleşimde kaynak yönü kalır.
struct Orient {
    swap: bool,
    flip_x: bool,
    flip_y: bool,
}

impl Orient {
    fn new(ctm: &Matrix) -> Self {
        let Matrix { a, b, c, d, .. } = *ctm;
        if (a * d).abs() >= (b * c).abs() {
            Self { swap: false, flip_x: a < 0., flip_y: d < 0. }
        } else {
            // Ekranın X'i kaynağın y'sinden, Y'si kaynağın x'inden gelir.
            Self { swap: true, flip_x: c <= 0., flip_y: b <= 0. }
        }
    }

    /// Ekran boyutu (kaynak `w` x `h`).
    fn size(&self, (w, h): (usize, usize)) -> (usize, usize) {
        if self.swap { (h, w) } else { (w, h) }
    }

    fn is_identity(&self) -> bool {
        !self.swap && !self.flip_x && !self.flip_y
    }

    /// Ekrandaki (x, y) pikselinin kaynak pikseli.
    fn source(&self, (x, y): (usize, usize), (w, h): (usize, usize)) -> (usize, usize) {
        if self.swap {
            (if self.flip_y { w - 1 - y } else { y }, if self.flip_x { h - 1 - x } else { x })
        } else {
            (if self.flip_x { w - 1 - x } else { x }, if self.flip_y { h - 1 - y } else { y })
        }
    }
}

fn pixels_ok(image: &Image) -> bool {
    let (w, h) = (u64::from(image.width()), u64::from(image.height()));
    w > 0 && h > 0 && w * h <= MAX_PIXELS
}

/// Resmi MuPDF'in çizim aygıtıyla (renk uzayı, ICC, CMYK, yumuşak maske doğru işlenir) ekran yönünde RGBA piksellere çizer.
/// Boyut sınırı çözmeden önce resim ve maske için denetlenir. Piksel sonucu önceden çarpılmış alfalıdır; PNG yazıcı çözer.
fn oriented_rgba(image: &Image, ctm: &Matrix) -> Result<Pixmap, CoreError> {
    let invalid = |_| CoreError::ImageInvalid;
    if !pixels_ok(image) || image.mask().is_some_and(|m| !pixels_ok(&m)) {
        return Err(CoreError::ImageInvalid);
    }
    let (w, h) = (image.width() as usize, image.height() as usize);
    let mut upright = Pixmap::new_with_w_h(&Colorspace::device_rgb(), w as i32, h as i32, true).map_err(invalid)?;
    upright.clear().map_err(invalid)?;
    {
        // Birim kare, sol üstü (0,0) olacak biçimde piksel boyuna açılır (stext dönüşümüyle aynı: y aşağı).
        let device = Device::from_pixmap(&upright).map_err(invalid)?;
        let ctm = Matrix::new(w as f32, 0., 0., h as f32, 0., 0.);
        // Yumuşak maske PDF yorumlayıcısındaki gibi kırpma olarak uygulanır (kapsama = alfa). shortcut: Matte (önceden çarpılmış maske rengi) yok sayılır.
        let mask = image.mask();
        if let Some(mask) = &mask {
            device.clip_image_mask(mask, &ctm).map_err(invalid)?;
        }
        device.fill_image(image, &ctm, 1., ColorParams::default()).map_err(invalid)?;
        if mask.is_some() {
            device.pop_clip().map_err(invalid)?;
        }
    }
    let orient = Orient::new(ctm);
    if orient.is_identity() {
        return Ok(upright);
    }
    // Yönlendirme tam piksel kopyasıdır (çizimde yeniden örnekleme olmaz); dönüşte ikinci bir tampon gerekir.
    let (ow, oh) = orient.size((w, h));
    let mut out = Pixmap::new_with_w_h(&Colorspace::device_rgb(), ow as i32, oh as i32, true).map_err(invalid)?;
    let (sstride, dstride) = (upright.stride() as usize, out.stride() as usize);
    let src = upright.samples();
    let dst = out.samples_mut();
    for y in 0..oh {
        for x in 0..ow {
            let (sx, sy) = orient.source((x, y), (w, h));
            dst[y * dstride + x * 4..][..4].copy_from_slice(&src[sy * sstride + sx * 4..][..4]);
        }
    }
    Ok(out)
}

/// Hiç saydam piksel yoksa aynı resmin alfasız RGB kopyası (JPEG için); saydamlık varsa `None`.
fn opaque_rgb(rgba: &Pixmap) -> Result<Option<Pixmap>, CoreError> {
    let invalid = |_| CoreError::ImageInvalid;
    let (w, h) = (rgba.width() as usize, rgba.height() as usize);
    let (stride, src) = (rgba.stride() as usize, rgba.samples());
    if (0..h).any(|y| (0..w).any(|x| src[y * stride + x * 4 + 3] != 255)) {
        return Ok(None);
    }
    let mut rgb = Pixmap::new_with_w_h(&Colorspace::device_rgb(), w as i32, h as i32, false).map_err(invalid)?;
    let dstride = rgb.stride() as usize;
    let dst = rgb.samples_mut();
    for y in 0..h {
        for x in 0..w {
            dst[y * dstride + x * 3..][..3].copy_from_slice(&src[y * stride + x * 4..][..3]);
        }
    }
    Ok(Some(rgb))
}

/// Sayfayı ara modele çevirir; görünmez metin (OCR katmanı gibi) atılır (M7).
pub(crate) fn page_model(page: &mupdf::Page, links: &[(Rect, String)], images: &mut ImageSink) -> Result<PageModel, CoreError> {
    page_model_with(page, links, images, false)
}

/// `keep_invisible`: görünmez metni (OCR katmanı) de al.
/// Tablolar `TABLE_HUNT` ile değil, sayfadaki ince çizgilerden ve satır hizasından bulunur (`layout`): MuPDF'in av düzyazıyı da tablo sayabiliyor.
pub(crate) fn page_model_with(page: &mupdf::Page, links: &[(Rect, String)], images: &mut ImageSink, keep_invisible: bool) -> Result<PageModel, CoreError> {
    let bounds = page.bounds().map_err(fail)?;
    let text_page = page.to_text_page(TextPageFlags::PRESERVE_IMAGES | TextPageFlags::COLLECT_VECTORS).map_err(fail)?;
    let origin = (bounds.x0, bounds.y0);
    let vectors: Vec<VectorRect> = text_page
        .blocks()
        .filter(|b| b.r#type() == TextBlockType::Vector)
        .map(|b| {
            let r = b.bounds();
            VectorRect { bbox: [r.x0 - origin.0, r.y0 - origin.1, r.x1 - origin.0, r.y1 - origin.1], stroked: b.vector_flags().is_some_and(|f| f & 1 != 0) }
        })
        .collect();
    let lines = layout::split_lines(&vectors);
    let mut walker = Walker { links, images, keep_invisible, origin, lines: &lines, blocks: Vec::new() };
    walker.walk(text_page.blocks())?;
    let width = bounds.x1 - bounds.x0;
    let blocks = layout::assemble(walker.blocks, &lines, width);
    Ok(PageModel { width, height: bounds.y1 - bounds.y0, blocks })
}

struct Walker<'a> {
    links: &'a [(Rect, String)],
    images: &'a mut ImageSink,
    keep_invisible: bool,
    origin: (f32, f32),
    /// Üstü çizili yazıyı bulmak için ince çizgiler (yatay olanlar y'ye göre sıralı).
    lines: &'a Lines,
    blocks: Vec<Block>,
}

/// Sabit aralıklı (kod) yazı tipi adları; `Monotype` gibi adlar sayılmaz.
fn is_mono_font(font: &mupdf::Font) -> bool {
    let name = font.name().to_lowercase();
    let named = ["consolas", "courier", "menlo", "monaco", "source code", "lucida console", "cascadia", "fira code", "typewriter", "andale mono"].iter().any(|n| name.contains(n))
        || (name.contains("mono") && !name.contains("monotype"));
    named || font.is_monospaced()
}

/// Bir karakter: yazı, boyut, boya bayrakları, merkez, [üst, alt] kutu, (kalın, italik, sabit aralıklı).
struct Ch {
    c: char,
    size: f32,
    flags: TextCharFlags,
    center: (f32, f32),
    extent: (f32, f32),
    /// Karakter kutusunun yatay aralığı.
    x: (f32, f32),
    style: (bool, bool, bool),
}

impl Walker<'_> {
    fn bbox(&self, r: Rect) -> [f32; 4] {
        [r.x0 - self.origin.0, r.y0 - self.origin.1, r.x1 - self.origin.0, r.y1 - self.origin.1]
    }

    fn walk<'b>(&mut self, blocks: impl Iterator<Item = TextBlock<'b>>) -> Result<(), CoreError> {
        for block in blocks {
            match block.r#type() {
                TextBlockType::Text => {
                    let lines: Vec<Line> = block.lines().filter_map(|l| self.line(&l)).collect();
                    if !lines.is_empty() {
                        self.blocks.push(Block::Text { lines, bbox: self.bbox(block.bounds()), quote: false });
                    }
                }
                TextBlockType::Image => self.image(&block)?,
                _ => {}
            }
        }
        Ok(())
    }

    fn image(&mut self, block: &TextBlock) -> Result<(), CoreError> {
        if self.images.skip {
            return Ok(());
        }
        let (Some(image), Some(ctm)) = (block.image(), block.ctm()) else { return Ok(()) };
        let bounds = block.bounds();
        if bounds.x1 - bounds.x0 < MIN_IMAGE_PT && bounds.y1 - bounds.y0 < MIN_IMAGE_PT {
            return Ok(());
        }
        match self.images.write(&image, &ctm) {
            Ok(name) => self.blocks.push(Block::Image { name, bbox: self.bbox(bounds) }),
            // Okunamayan ya da çok büyük resim atlanır; metin yine gelir. Yazma hataları üste çıkar.
            Err(CoreError::ImageInvalid) => self.images.failed += 1,
            Err(error) => return Err(error),
        }
        Ok(())
    }

    /// Üstü çizili karakterler: camın ortasından geçen, camdan ince (≤ 0,15 yükseklik) ve kapsadığı yazıdan uzun olmayan (±2 pt) yatay çizgi.
    /// Daha uzun çizgi (ayraç, kenarlık) ya da yazının altından geçen çizgi (alt çizgi) üstü çizili sayılmaz.
    fn struck(&self, chars: &[Ch]) -> Vec<bool> {
        let mut out = vec![false; chars.len()];
        let h = &self.lines.h;
        let lo = chars.iter().map(|c| c.extent.0).fold(f32::MAX, f32::min) - self.origin.1;
        let hi = chars.iter().map(|c| c.extent.1).fold(f32::MIN, f32::max) - self.origin.1;
        let start = h.partition_point(|l| l.y < lo);
        for line in h[start..].iter().take_while(|l| l.y <= hi) {
            let covered: Vec<usize> = (0..chars.len())
                .filter(|&i| {
                    let ch = &chars[i];
                    let (top, bottom) = (ch.extent.0 - self.origin.1, ch.extent.1 - self.origin.1);
                    let height = bottom - top;
                    let x = ch.center.0 - self.origin.0;
                    ch.c != ' ' && (line.y - (top + bottom) / 2.).abs() <= 0.18 * height && line.t <= 0.15 * height && x >= line.x0 - 0.5 && x <= line.x1 + 0.5
                })
                .collect();
            let Some(first) = covered.first() else { continue };
            let (left, right) = covered.iter().fold((chars[*first].x.0, chars[*first].x.1), |(l, r), &i| (l.min(chars[i].x.0), r.max(chars[i].x.1)));
            if line.x1 - line.x0 <= (right - self.origin.0 - (left - self.origin.0)) + 2. {
                covered.iter().for_each(|&i| out[i] = true);
            }
        }
        out
    }

    fn line(&self, line: &TextLine) -> Option<Line> {
        let chars: Vec<Ch> = line_chars(line, self.keep_invisible).collect();
        let struck = self.struck(&chars);
        let mut spans: Vec<Span> = Vec::new();
        for (ch, strike) in chars.iter().zip(struck) {
            let (font_bold, italic, mono) = ch.style;
            let bold = font_bold || ch.flags.contains(TextCharFlags::BOLD);
            let link = self.links.iter().find(|(r, _)| ch.center.0 >= r.x0 && ch.center.0 <= r.x1 && ch.center.1 >= r.y0 && ch.center.1 <= r.y1).map(|(_, uri)| uri.clone());
            match spans.last_mut() {
                // Boşluk komşu parçanın biçimini alır (çizgi sözcükler arasında kesilmez).
                Some(s) if s.bold == bold && s.italic == italic && s.link == link && s.mono == mono && (s.size - ch.size).abs() < 0.5 && (s.strike == strike || ch.c == ' ') => s.text.push(ch.c),
                _ => spans.push(Span { text: ch.c.to_string(), size: ch.size, bold, italic, link, mono, strike }),
            }
        }
        if spans.iter().all(|s| s.text.trim().is_empty()) {
            return None;
        }
        Some(Line { spans, bbox: self.bbox(line.bounds()), block_break: false })
    }
}

/// Satırın görünür karakterleri. Sekme gibi boşluk denetim karakterleri boşluğa çevrilir; sözcükler yapışmaz.
fn line_chars<'l>(line: &'l TextLine, keep_invisible: bool) -> impl Iterator<Item = Ch> + 'l {
    line.chars().filter_map(move |ch| {
        let c = ch.char()?;
        let c = if c.is_whitespace() { ' ' } else if c.is_control() { return None } else { c };
        let flags = ch.flags();
        // Ne dolgu ne çizgi (görünmez metin, OCR katmanı) ya da boya opaklığı sıfır: atılır.
        let painted = flags.intersects(TextCharFlags::FILLED | TextCharFlags::STROKED) && ch.argb() >> 24 != 0;
        if !keep_invisible && !painted {
            return None;
        }
        let Quad { ul, ur, ll, lr } = ch.quad();
        let center = ((ul.x + ur.x + ll.x + lr.x) / 4., (ul.y + ur.y + ll.y + lr.y) / 4.);
        let extent = (ul.y.min(ur.y), ll.y.max(lr.y));
        let x = (ul.x.min(ll.x), ur.x.max(lr.x));
        let style = ch.font().map_or((false, false, false), |f| {
            let name = f.name().to_lowercase();
            (f.is_bold() || name.contains("bold") || name.contains("black"), f.is_italic() || name.contains("italic") || name.contains("oblique"), is_mono_font(&f))
        });
        Some(Ch { c, size: ch.size(), flags, center, extent, x, style })
    })
}
