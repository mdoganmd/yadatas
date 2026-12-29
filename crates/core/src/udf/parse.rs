//! `content.xml` ayrıştırıcısı: küçük bir XML okuyucu ve UDF ağacının kendi türlerine çevrilmesi.
//! Metin hiç kaybolmaz: kırpılan aralıklar sınırda kesilir, hiçbir öğeye bağlanmayan metin ayrı paragraf olur.

use super::*;

#[derive(Default)]
struct Node {
    tag: String,
    attrs: Vec<(String, String)>,
    kids: Vec<Node>,
    text: String,
    /// Yalnız boşluk olan metin parçaları; <content> CDATA içermiyorsa kapanışta metne eklenir.
    ws: String,
    had_cdata: bool,
}

impl Node {
    fn attr(&self, k: &str) -> Option<&str> {
        self.attrs.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str())
    }
    fn num(&self, k: &str) -> Option<f32> {
        self.attr(k).and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| v.is_finite())
    }
    /// Sonlu sayıyı [lo, hi] aralığına kıstırır; makul olmayan değer yerleşimi bozmasın.
    fn clamped(&self, k: &str, lo: f32, hi: f32) -> Option<f32> {
        self.num(k).map(|v| v.clamp(lo, hi))
    }
    /// Konum ve uzunluk tam sayı olarak okunur (f32 yalnız 2^24'e kadar kesindir).
    fn uint(&self, k: &str) -> Option<usize> {
        let v = self.attr(k)?.trim();
        v.parse().ok().or_else(|| v.parse::<f64>().ok().filter(|f| f.is_finite() && *f >= 0.0).map(|f| f as usize))
    }
    fn flag(&self, k: &str) -> Option<bool> {
        self.attr(k).map(|v| v == "true")
    }
    fn child(&self, t: &str) -> Option<&Node> {
        self.kids.iter().find(|k| k.tag == t)
    }
}

const MAX_DEPTH: usize = 256;

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut r = s;
    while let Some(p) = r.find('&') {
        out.push_str(&r[..p]);
        r = &r[p..];
        let decoded = r.find(';').filter(|e| *e <= 10).and_then(|e| {
            let ent = &r[1..e];
            let ch = match ent {
                "lt" => Some('<'),
                "gt" => Some('>'),
                "amp" => Some('&'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ => ent.strip_prefix('#').and_then(|n| match n.strip_prefix(['x', 'X']) {
                    Some(h) => u32::from_str_radix(h, 16).ok(),
                    None => n.parse().ok(),
                }).and_then(char::from_u32),
            };
            ch.map(|c| (c, e))
        });
        match decoded {
            Some((c, e)) => {
                out.push(c);
                r = &r[e + 1..];
            }
            None => {
                out.push('&');
                r = &r[1..];
            }
        }
    }
    out.push_str(r);
    out
}

/// Kök öğeyi döndürür; kapanmamış ya da eşleşmeyen etiket, bozuk nitelik `None` verir.
fn parse_xml(s: &str) -> Option<Node> {
    let mut stack = vec![Node::default()];
    let mut i = 0;
    while i < s.len() {
        let rest = &s[i..];
        if let Some(r) = rest.strip_prefix("<![CDATA[") {
            let e = r.find("]]>")?;
            let top = stack.last_mut()?;
            top.had_cdata = true;
            top.ws.clear();
            top.text.push_str(&r[..e]);
            i += 9 + e + 3;
        } else if rest.starts_with("<?") {
            i += rest.find("?>")? + 2;
        } else if rest.starts_with("<!--") {
            i += rest.find("-->")? + 3;
        } else if rest.starts_with("<!") {
            // shortcut: iç alt kümeli DOCTYPE ([...]) desteklenmez; UDF/properties dosyalarında yok.
            i += rest.find('>')? + 1;
        } else if rest.starts_with("</") {
            let e = rest.find('>')?;
            let mut n = stack.pop()?;
            if !n.had_cdata {
                let ws = std::mem::take(&mut n.ws);
                n.text.push_str(&ws);
            }
            if stack.is_empty() || n.tag != rest[2..e].trim() {
                return None;
            }
            stack.last_mut()?.kids.push(n);
            i += e + 1;
        } else if rest.starts_with('<') {
            let b = rest.as_bytes();
            let (mut j, mut q) = (1, 0u8);
            while j < b.len() {
                if q != 0 {
                    if b[j] == q {
                        q = 0;
                    }
                } else if b[j] == b'"' || b[j] == b'\'' {
                    q = b[j];
                } else if b[j] == b'>' {
                    break;
                }
                j += 1;
            }
            if j >= b.len() {
                return None;
            }
            let mut inner = &rest[1..j];
            let selfclose = inner.ends_with('/');
            if selfclose {
                inner = &inner[..inner.len() - 1];
            }
            let name_end = inner.find(char::is_whitespace).unwrap_or(inner.len());
            let mut n = Node { tag: inner[..name_end].to_string(), ..Default::default() };
            let mut r = inner[name_end..].trim_start();
            while !r.is_empty() {
                let eq = r.find('=')?;
                let rest_v = r[eq + 1..].trim_start();
                let qc = rest_v.chars().next().filter(|c| *c == '"' || *c == '\'')?;
                let close = rest_v[1..].find(qc)? + 1;
                n.attrs.push((r[..eq].trim().to_string(), unescape(&rest_v[1..close])));
                r = rest_v[close + 1..].trim_start();
            }
            if selfclose {
                stack.last_mut()?.kids.push(n);
            } else if stack.len() > MAX_DEPTH {
                return None;
            } else {
                stack.push(n);
            }
            i += j + 1;
        } else {
            let e = rest.find('<').unwrap_or(rest.len());
            let t = unescape(&rest[..e]);
            let top = stack.last_mut()?;
            // <content> içindeki boşluklar CDATA yoksa metindir; CDATA varsa biçimlendirme boşluğudur.
            if !t.trim().is_empty() {
                if !top.had_cdata {
                    let ws = std::mem::take(&mut top.ws);
                    top.text.push_str(&ws);
                }
                top.text.push_str(&t);
            } else if top.tag == "content" && !top.had_cdata {
                top.ws.push_str(&t);
            }
            i += e;
        }
    }
    if stack.len() != 1 {
        return None;
    }
    stack.pop()?.kids.into_iter().next()
}

/// `documentproperties.xml`: `<entry key="uyapdogrulamakodu">…</entry>`; Java `anahtar=değer` satırları da kabul edilir.
pub(super) fn verify_code(s: &str) -> Option<String> {
    let s = s.trim_start_matches('\u{feff}');
    let code = match parse_xml(s) {
        Some(root) => root.kids.iter().find(|e| e.tag == "entry" && e.attr("key") == Some("uyapdogrulamakodu")).map(|e| e.text.trim().to_string()),
        None => s.lines().find_map(|l| l.trim().strip_prefix("uyapdogrulamakodu").and_then(|r| r.trim_start().strip_prefix(['=', ':'])).map(|v| v.trim().to_string())),
    };
    code.filter(|c| !c.is_empty())
}

fn b64(s: &str) -> Vec<u8> {
    let (mut out, mut acc, mut n) = (Vec::new(), 0u32, 0);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => continue,
        };
        acc = acc << 6 | u32::from(v);
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((acc >> n) as u8);
            acc &= (1 << n) - 1;
        }
    }
    out
}

fn align_of(n: &Node) -> Align {
    match n.attr("Alignment") {
        Some("1") => Align::Center,
        Some("2") => Align::Right,
        Some("3") => Align::Justify,
        _ => Align::Left,
    }
}

struct Ctx<'a> {
    text: &'a [u16],
    styles: &'a HashMap<String, Style>,
    root_resolver: String,
    /// Parçaların kapladığı [başlangıç, bitiş) aralıkları; sonda sıralanıp birleştirilir.
    covered: Vec<(usize, usize)>,
    /// Kopyalanabilecek toplam parça uzunluğu (UTF-16 birimi). Aralıklar üst üste binebildiğinden
    /// sınırsız olursa kötü niyetli UDF belleği doldurur: 4 × metin + sabit pay.
    budget: usize,
    over_budget: bool,
    /// Son sıfırlamadan beri görülen en küçük `startOffset` (üst düzey blokların yerini bulmak için).
    first_start: Option<usize>,
    /// ListId başına açık düzeyler: (ListLevel, sayaç), düzeye göre artan.
    counters: HashMap<String, Vec<(usize, usize)>>,
}

impl Ctx<'_> {
    fn range(&mut self, n: &Node) -> (usize, usize) {
        let len = self.text.len();
        let o = n.uint("startOffset").unwrap_or(0).min(len);
        let e = o.saturating_add(n.uint("length").unwrap_or(0)).min(len);
        self.covered.push((o, e));
        self.first_start = Some(self.first_start.map_or(o, |f| f.min(o)));
        (o, e)
    }

    fn runs(&mut self, n: &Node, par: &Node, out: &mut Vec<Run>) {
        let kind = match n.tag.as_str() {
            "field" => RunKind::Field,
            "space" => RunKind::Space,
            "tab" => RunKind::Tab,
            _ => RunKind::Text, // tanınmayan ama konumu olan öğe de düz metin sayılır
        };
        let (o, e) = self.range(n);
        match self.budget.checked_sub(e - o) {
            Some(b) => self.budget = b,
            None => {
                self.over_budget = true;
                return;
            }
        }
        let raw = String::from_utf16_lossy(&self.text[o..e]);
        let res = n.attr("resolver").or(par.attr("resolver")).unwrap_or(&self.root_resolver);
        let st = self.styles.get(res).cloned().unwrap_or_default();
        // Parçanın kendi stili varsa o paragraftan önce gelir; yoksa paragraf stilden önce.
        let own = n.attr("resolver").is_some();
        let flag = |k: &str, style: Option<bool>| n.flag(k).or(if own { style.or(par.flag(k)) } else { par.flag(k).or(style) }).unwrap_or(false);
        let size = |node: &Node| node.clamped("size", 1.0, 1000.0);
        let size = size(n).or(if own { st.size.or_else(|| size(par)) } else { size(par).or(st.size) });
        let (of_style, of_par) = (st.family.as_deref(), par.attr("family"));
        let family = n.attr("family").or(if own { of_style.or(of_par) } else { of_par.or(of_style) });
        let mk = |text: &str, kind| Run {
            kind,
            text: text.to_string(),
            bold: flag("bold", st.bold),
            italic: flag("italic", st.italic),
            underline: n.flag("underline").unwrap_or(false),
            size,
            family: family.map(str::to_string),
            color: n.attr("foreground").and_then(|v| v.trim().parse::<i64>().ok()).map(|c| (c as u32) & 0xff_ffff),
        };
        if kind == RunKind::Tab && raw.is_empty() {
            out.push(mk(&raw, kind));
            return;
        }
        // `tab` öğesi sekmeden fazlasını kapsıyorsa o metin de kaybolmaz.
        let kind = if kind == RunKind::Tab { RunKind::Text } else { kind };
        for (k, piece) in raw.split('\t').enumerate() {
            if k > 0 {
                out.push(mk("\t", RunKind::Tab));
            }
            if !piece.is_empty() {
                out.push(mk(piece, kind));
            }
        }
    }

    /// Liste paragrafının imi; numaralıysa sayacı ilerletir.
    // shortcut: iç içe düzeyler, z'den sonraki harfler ve madde imleri resmi editörde doğrulanmadı.
    fn marker(&mut self, p: &Node) -> Option<String> {
        if p.flag("Bulleted") == Some(true) {
            let glyph = match p.attr("BulletType").and_then(|t| t.strip_prefix("BULLET_TYPE_")) {
                Some("RECTANGLE") => "■",
                Some("ARROW") => "➤",
                Some("DIAMOND") => "◆",
                Some("DIAMOND_2") => "◊",
                Some("TRIANGLE") => "▲",
                Some("RECTANGLE_D") => "□",
                _ => "•",
            };
            return Some(glyph.to_string());
        }
        if p.flag("Numbered") != Some(true) {
            return None;
        }
        let level = p.uint("ListLevel").unwrap_or(1);
        let stack = self.counters.entry(p.attr("ListId").unwrap_or("").to_string()).or_default();
        while stack.last().is_some_and(|l| l.0 > level) {
            stack.pop();
        }
        let n = match stack.last_mut() {
            Some(l) if l.0 == level => {
                l.1 += 1;
                l.1
            }
            _ => {
                stack.push((level, 1));
                1
            }
        };
        let kind = p.attr(&format!("SecListTypeLevel{level}")).filter(|k| !k.is_empty()).or(p.attr("NumberType"));
        Some(number_marker(kind.unwrap_or(""), n))
    }

    fn paragraph(&mut self, p: &Node) -> Vec<Block> {
        let mut tab_stops: Vec<(f32, Align)> = p.attr("TabSet").map(|t| t.split(',').filter_map(tab_stop).collect()).unwrap_or_default();
        tab_stops.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut marker = self.marker(p);
        let align = align_of(p);
        let mut new = |runs| Paragraph {
            marker: marker.take(),
            align,
            left_indent: p.clamped("LeftIndent", -5000.0, 5000.0).unwrap_or(0.0),
            right_indent: p.clamped("RightIndent", -5000.0, 5000.0).unwrap_or(0.0),
            first_line: p.clamped("FirstLineIndent", -5000.0, 5000.0).unwrap_or(0.0),
            hanging: p.clamped("Hanging", -5000.0, 5000.0).unwrap_or(0.0),
            line_spacing: p.clamped("LineSpacing", 0.0, 100.0).unwrap_or(0.0),
            space_above: p.clamped("SpaceAbove", 0.0, 5000.0).unwrap_or(0.0),
            space_below: p.clamped("SpaceBelow", 0.0, 5000.0).unwrap_or(0.0),
            tab_stops: tab_stops.clone(),
            runs,
        };
        let (mut out, mut runs) = (Vec::new(), Vec::new());
        for k in &p.kids {
            if k.tag == "image" {
                if !runs.is_empty() {
                    out.push(Block::Paragraph(new(std::mem::take(&mut runs))));
                }
                out.push(image(k, align));
            } else if matches!(k.tag.as_str(), "content" | "field" | "space" | "tab") || k.attr("startOffset").is_some() {
                self.runs(k, p, &mut runs);
            }
        }
        if !runs.is_empty() || out.is_empty() {
            out.push(Block::Paragraph(new(runs)));
        }
        out
    }

    fn blocks_of(&mut self, n: &Node) -> Vec<Block> {
        n.kids.iter().flat_map(|k| self.block(k)).collect()
    }

    fn block(&mut self, k: &Node) -> Vec<Block> {
        match k.tag.as_str() {
            "paragraph" => self.paragraph(k),
            "image" => vec![image(k, Align::Left)],
            "table" => {
                let table_spans = column_spans(k);
                let rows = k
                    .kids
                    .iter()
                    .filter(|r| r.tag == "row")
                    .map(|r| {
                        let cells: Vec<Vec<Block>> = r.kids.iter().filter(|c| c.tag == "cell").map(|c| self.blocks_of(c)).collect();
                        let fits = |s: &Vec<f32>| s.len() == cells.len();
                        let spans = column_spans(r).filter(fits).or_else(|| table_spans.clone().filter(fits)).unwrap_or_default();
                        Row { spans, min_height: r.clamped("height", 0.0, 5000.0).unwrap_or(0.0), cells }
                    })
                    .collect();
                vec![Block::Table(Table { rows, border: k.attr("border") == Some("borderCell") })]
            }
            _ => Vec::new(),
        }
    }
}

/// `columnSpans="91,109"`; biri bile pozitif, makul bir sayı değilse hiçbiri kullanılmaz.
fn column_spans(n: &Node) -> Option<Vec<f32>> {
    n.attr("columnSpans")?.split(',').map(|s| s.trim().parse::<f32>().ok().filter(|v| *v > 0.0 && *v <= 1e6)).collect()
}

/// `konum:hizalama:dolgu`; hizalama javax.swing.text.TabStop değeridir (1 sağ, 2 orta, diğerleri sol).
/// Ondalık durak (4) sağ durak gibi yaklaşık dizilir.
fn tab_stop(s: &str) -> Option<(f32, Align)> {
    let mut parts = s.split(':');
    let pos = parts.next()?.trim().parse::<f32>().ok().filter(|v| (0.0..=5000.0).contains(v))?;
    let align = match parts.next().map(str::trim) {
        Some("1" | "4") => Align::Right,
        Some("2") => Align::Center,
        _ => Align::Left,
    };
    Some((pos, align))
}

fn number_marker(kind: &str, n: usize) -> String {
    let kind = kind.strip_prefix("NUMBER_TYPE_").unwrap_or("");
    let text = if kind.starts_with("CHAR_SMALL") {
        letters(n)
    } else if kind.starts_with("CHAR_BIG") {
        letters(n).to_uppercase()
    } else if kind.starts_with("ROMAN_SMALL") {
        roman(n)
    } else if kind.starts_with("ROMAN_BIG") {
        roman(n).to_uppercase()
    } else if kind.starts_with("NUMBER") {
        n.to_string()
    } else {
        return format!("{n}.");
    };
    // Resmi editör iki yazımı da kullanır ve sonuna sayı ekleyebilir (`_PARANTHESE_2`).
    let suffix = if kind.contains("_PARANTHESE") || kind.contains("_PARENTHESIS") { ")" } else if kind.ends_with("_TRE") { "-" } else { "." };
    text + suffix
}

/// a … z, aa, ab …
fn letters(mut n: usize) -> String {
    let mut out = Vec::new();
    while n > 0 {
        n -= 1;
        out.push(b'a' + (n % 26) as u8);
        n /= 26;
    }
    out.iter().rev().map(|&b| b as char).collect()
}

fn roman(mut n: usize) -> String {
    // 3999'dan büyüğü ondalık yazılır: kötü niyetli dosyada im sınırsız uzamasın.
    if n > 3999 {
        return n.to_string();
    }
    let mut out = String::new();
    for (value, digit) in [(1000, "m"), (900, "cm"), (500, "d"), (400, "cd"), (100, "c"), (90, "xc"), (50, "l"), (40, "xl"), (10, "x"), (9, "ix"), (5, "v"), (4, "iv"), (1, "i")] {
        while n >= value {
            out.push_str(digit);
            n -= value;
        }
    }
    out
}

/// Bozuk ya da boş resim de blok olur: dizgi onu atlar ve belge eksik sayılır.
fn image(n: &Node, align: Align) -> Block {
    Block::Image(ImageBlock { png: b64(n.attr("imageData").unwrap_or_default()), align })
}

fn header_footer(n: &Node, ctx: &mut Ctx) -> HeaderFooter {
    let page_number = n.attrs.iter().any(|(k, _)| k.starts_with("pageNumber-")).then(|| PageNumberStyle {
        bold: n.flag("pageNumber-fontBold").unwrap_or(false),
        italic: n.flag("pageNumber-fontItalic").unwrap_or(false),
        size: n.num("pageNumber-fontSize").unwrap_or(11.0),
        separator: n.attr("pageNumber-seperator").unwrap_or("/").to_string(),
    });
    // Üst ve alt bilgideki listeler gövdenin sayacını ilerletmez.
    let body_counters = std::mem::take(&mut ctx.counters);
    let blocks = ctx.blocks_of(n);
    ctx.counters = body_counters;
    HeaderFooter { start_page: n.num("startPage").map_or(1, |v| v.max(1.0) as u32), blocks, page_number }
}

/// UTF-8 ya da BOM'lu UTF-16; geçersiz bayt sessizce değiştirilmez.
pub(crate) fn parse_content_bytes(b: &[u8]) -> Result<UdfContent, CoreError> {
    let owned;
    let s: &str = match b {
        [0xFF, 0xFE, r @ ..] | [0xFE, 0xFF, r @ ..] => {
            let le = b[0] == 0xFF;
            if r.len() % 2 != 0 {
                return Err(CoreError::UdfOpenFailed);
            }
            let u: Vec<u16> = r.as_chunks::<2>().0.iter().map(|&c| if le { u16::from_le_bytes(c) } else { u16::from_be_bytes(c) }).collect();
            owned = String::from_utf16(&u).map_err(|_| CoreError::UdfOpenFailed)?;
            &owned
        }
        _ => std::str::from_utf8(b).map_err(|_| CoreError::UdfOpenFailed)?,
    };
    parse_content(s)
}

pub(crate) fn parse_content(xml: &str) -> Result<UdfContent, CoreError> {
    let root = parse_xml(xml.trim_start_matches('\u{feff}')).filter(|r| r.tag == "template").ok_or(CoreError::UdfOpenFailed)?;
    let text: Vec<u16> = root.child("content").map(|c| c.text.replace("\r\n", "\n").replace('\r', "\n").encode_utf16().collect()).unwrap_or_default();

    let pf = root.child("properties").and_then(|p| p.child("pageFormat"));
    let g = |k: &str, d: f32| pf.and_then(|p| p.num(k)).unwrap_or(d);
    let (mut w, mut h) = (595.0, 842.0);
    if pf.and_then(|p| p.attr("paperOrientation")) == Some("2") {
        std::mem::swap(&mut w, &mut h);
    }
    let page = PageFormat {
        width_pt: w,
        height_pt: h,
        left: g("leftMargin", 72.0),
        right: g("rightMargin", 72.0),
        top: g("topMargin", 72.0),
        bottom: g("bottomMargin", 72.0),
        header_offset: g("headerFOffset", 20.0),
        footer_offset: g("footerFOffset", 20.0),
    };

    let styles: HashMap<String, Style> = root
        .child("styles")
        .map(|ss| {
            ss.kids
                .iter()
                .map(|s| (s.attr("name").unwrap_or("").to_string(), Style { family: s.attr("family").map(str::to_string), size: s.clamped("size", 1.0, 1000.0), bold: s.flag("bold"), italic: s.flag("italic") }))
                .collect()
        })
        .unwrap_or_default();

    let elements = root.child("elements");
    let mut ctx = Ctx {
        text: &text,
        styles: &styles,
        root_resolver: elements.and_then(|e| e.attr("resolver")).unwrap_or("hvl-default").to_string(),
        covered: Vec::new(),
        budget: text.len().saturating_mul(4).saturating_add(1_000_000),
        over_budget: false,
        first_start: None,
        counters: HashMap::new(),
    };
    let (mut items, mut header, mut footer): (Vec<(Option<usize>, Block)>, _, _) = (Vec::new(), None, None);
    for k in elements.map(|e| e.kids.as_slice()).unwrap_or_default() {
        ctx.first_start = None;
        match k.tag.as_str() {
            // İlki geçerlidir; sonrakiler belgedeki yerinde gövdeye girer.
            "header" if header.is_none() => header = Some(header_footer(k, &mut ctx)),
            "footer" if footer.is_none() => footer = Some(header_footer(k, &mut ctx)),
            tag => {
                let bs = if matches!(tag, "header" | "footer") { ctx.blocks_of(k) } else { ctx.block(k) };
                items.extend(bs.into_iter().map(|b| (ctx.first_start, b)));
            }
        }
    }

    if ctx.over_budget {
        return Err(CoreError::UdfOpenFailed);
    }

    // Hiçbir parçaya bağlanmayan metin satır satır paragraf olur; özgün sıraya yakın yere konur.
    // Aralıklar birleştirilir, boşluklar soldan sağa gezilir; yerleştirme noktası tek yönlü ilerler (doğrusal).
    ctx.covered.sort_unstable();
    let mut gaps = Vec::new();
    let mut pos = 0;
    for &(o, e) in &ctx.covered {
        if o > pos {
            gaps.push((pos, o));
        }
        pos = pos.max(e);
    }
    if pos < text.len() {
        gaps.push((pos, text.len()));
    }
    let (mut added, mut at): (Vec<(usize, Block)>, usize) = (Vec::new(), 0);
    for (a, b) in gaps {
        while at < items.len() && !items[at].0.is_some_and(|s| s > a) {
            at += 1;
        }
        for line in String::from_utf16_lossy(&text[a..b]).lines().filter(|l| !l.trim().is_empty()) {
            let run = Run { kind: RunKind::Text, text: line.to_string(), bold: false, italic: false, underline: false, size: None, family: None, color: None };
            added.push((at, Block::Paragraph(Paragraph { runs: vec![run], ..Default::default() })));
        }
    }
    let mut body = Vec::with_capacity(items.len() + added.len());
    let mut added = added.into_iter().peekable();
    for (idx, (_, b)) in items.into_iter().enumerate() {
        while added.peek().is_some_and(|(p, _)| *p == idx) {
            body.extend(added.next().map(|(_, b)| b));
        }
        body.push(b);
    }
    body.extend(added.map(|(_, b)| b));

    let web_id = root
        .child("webID")
        .and_then(|w| w.attr("id"))
        .map(|id| id.split_whitespace().collect::<Vec<_>>().join(" ").chars().filter(|c| !c.is_control()).collect::<String>())
        .filter(|id| (1..=128).contains(&id.chars().count()));

    Ok(UdfContent { text: text.clone(), page, styles: styles.clone(), body, header, footer, web_id })
}
