//! PDF sayfasının MuPDF'siz ara modeli: `extract` üretir, `rules` Markdown'a çevirir.

/// Aynı biçimde (boyut, kalın, italik, bağlantı) yan yana duran metin parçası.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Span {
    pub text: String,
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub link: Option<String>,
    /// Sabit aralıklı (kod) yazı tipi.
    pub mono: bool,
    /// Ortasından yatay çizgi geçen yazı (üstü çizili).
    pub strike: bool,
}

/// `bbox`: [x0, y0, x1, y1], sayfa uzayı (y aşağı doğru).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Line {
    pub spans: Vec<Span>,
    pub bbox: [f32; 4],
    /// Bu satırın önünde orijinal (stext) blok sınırı var; düzen adımı iki bloğu tek blokta birleştirmiş olabilir.
    /// Sınırda satır sonu tiresi kaldırılmaz (iki ayrı parça, sarılmış sözcük değil).
    pub block_break: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Block {
    /// `quote`: solunda dikey çizgi olan blok (alıntı).
    Text { lines: Vec<Line>, bbox: [f32; 4], quote: bool },
    Table { rows: Vec<Vec<String>>, bbox: [f32; 4] },
    /// `name`: resim klasörü içindeki dosya adı (`resim-001.png`).
    Image { name: String, bbox: [f32; 4] },
    /// Metinsiz, sayfayı boydan boya kesen ince yatay çizgi (yatay çizgi `---`).
    Rule { bbox: [f32; 4] },
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PageModel {
    pub width: f32,
    pub height: f32,
    pub blocks: Vec<Block>,
}

/// Dışa aktarma sonucu: sayfalar ve yazılamayan resim sayısı (yazılan dosyalar `kept_images` ile bulunur).
pub(crate) struct MdPages {
    pub pages: Vec<PageModel>,
    pub failed: u32,
}
