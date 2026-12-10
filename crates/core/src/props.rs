use crate::error::CoreError;
use crate::workspace::Workspace;
use mupdf::pdf::{PdfDocument, PdfObject, Permission};
use mupdf::MetadataName;
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq)]
pub struct DocProperties {
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub keywords: Option<String>,
    pub creator: Option<String>,
    pub producer: Option<String>,
    pub created: Option<String>,
    pub modified: Option<String>,
    pub pdf_version: Option<String>,
    pub encrypted: bool,
    pub can_print: bool,
    pub can_copy: bool,
    pub can_annotate: bool,
    /// Form doldurma izni (`FORM` ya da `ANNOTATE`); kapalıyken de doldurulabilir (bilgi satırı için).
    pub can_fill_forms: bool,
    /// Düzenleme izni (`MODIFY`). Silme bu izinden bağımsız çalışır; yalnız bilgi satırı içindir.
    pub can_modify: bool,
    pub file_size: Option<u64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FontInfo {
    pub name: String,
    pub kind: String,
    pub embedded: bool,
}

/// `D:20261014094200+03'00'` -> `2026-10-14T09:42:00+03:00`; eksik parçalar varsayılanla doldurulur, saat dilimi yoksa eklenmez.
pub fn parse_pdf_date(s: &str) -> Option<String> {
    let s = s.trim();
    let s = s.strip_prefix("D:").unwrap_or(s);
    let digits = s.bytes().take_while(|c| c.is_ascii_digit()).count();
    if digits < 4 || digits % 2 != 0 || digits > 14 {
        return None;
    }
    let part = |from: usize, len: usize, default: u32| -> u32 {
        if digits >= from + len {
            s[from..from + len].parse().unwrap_or(default)
        } else {
            default
        }
    };
    let (year, month, day) = (part(0, 4, 0), part(4, 2, 1), part(6, 2, 1));
    let (hour, min, sec) = (part(8, 2, 0), part(10, 2, 0), part(12, 2, 0));
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || min > 59 || sec > 59 {
        return None;
    }
    let tz = &s[digits..];
    let zone = match tz.as_bytes().first() {
        None => String::new(),
        Some(b'Z') => "Z".into(),
        Some(&sign @ (b'+' | b'-')) => {
            let n: String = tz[1..].chars().filter(|c| c.is_ascii_digit()).collect();
            let (h, m) = (n.get(0..2).unwrap_or("00"), n.get(2..4).unwrap_or("00"));
            format!("{}{h}:{m}", sign as char)
        }
        Some(_) => return None,
    };
    Some(format!("{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}{zone}"))
}

fn text(doc: &mupdf::Document, name: MetadataName) -> Option<String> {
    let v = doc.metadata(name).ok()?;
    let v = v.trim();
    (!v.is_empty()).then(|| v.to_string())
}

pub(crate) fn properties(ws: &Workspace) -> Result<DocProperties, CoreError> {
    let doc = &ws.sources[ws.primary].doc.inner;
    let perms = PdfDocument::try_from(doc.clone()).map(|d| d.permissions()).unwrap_or_else(|_| Permission::all());
    Ok(DocProperties {
        title: text(doc, MetadataName::Title),
        author: text(doc, MetadataName::Author),
        subject: text(doc, MetadataName::Subject),
        keywords: text(doc, MetadataName::Keywords),
        creator: text(doc, MetadataName::Creator),
        producer: text(doc, MetadataName::Producer),
        created: text(doc, MetadataName::CreationDate).and_then(|d| parse_pdf_date(&d)),
        modified: text(doc, MetadataName::ModDate).and_then(|d| parse_pdf_date(&d)),
        pdf_version: text(doc, MetadataName::Format)
            .map(|f| f.trim_start_matches("PDF").trim().to_string())
            .filter(|v| !v.is_empty()),
        encrypted: doc.metadata(MetadataName::Encryption).map(|e| e.trim() != "None").unwrap_or(false),
        can_print: perms.contains(Permission::PRINT),
        can_copy: perms.contains(Permission::COPY),
        can_annotate: perms.contains(Permission::ANNOTATE),
        can_fill_forms: perms.intersects(Permission::FORM | Permission::ANNOTATE),
        can_modify: perms.contains(Permission::MODIFY),
        file_size: std::fs::metadata(ws.path()).ok().map(|m| m.len()),
    })
}

fn internal<T>(r: Result<T, mupdf::Error>) -> Result<T, CoreError> {
    r.map_err(|_| CoreError::Internal("font scan failed".into()))
}

fn name_of(o: &PdfObject) -> Option<String> {
    o.as_name().ok().map(|n| String::from_utf8_lossy(&n).into_owned())
}

fn strip_subset(name: &str) -> &str {
    match name.split_once('+') {
        Some((p, rest)) if p.len() == 6 && p.bytes().all(|c| c.is_ascii_uppercase()) => rest,
        _ => name,
    }
}

fn has_font_file(font: &PdfObject) -> Result<bool, CoreError> {
    let Some(desc) = internal(font.get_dict("FontDescriptor"))? else { return Ok(false) };
    for key in ["FontFile", "FontFile2", "FontFile3"] {
        if internal(desc.get_dict(key))?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

fn font_info(font: &PdfObject) -> Result<FontInfo, CoreError> {
    let kind = internal(font.get_dict("Subtype"))?.and_then(|o| name_of(&o)).unwrap_or_default();
    let base = internal(font.get_dict("BaseFont"))?.and_then(|o| name_of(&o)).unwrap_or_default();
    let embedded = match kind.as_str() {
        "Type3" => true,
        "Type0" => match internal(font.get_dict("DescendantFonts"))?.and_then(|a| a.get_array(0).ok().flatten()) {
            Some(d) => has_font_file(&d)?,
            None => false,
        },
        _ => has_font_file(font)?,
    };
    Ok(FontInfo { name: strip_subset(&base).to_string(), kind, embedded })
}

/// Ziyaret kümesi (kaynak, nesne numarası) ile tutulur; numarasız (doğrudan) nesneler her seferinde işlenir.
fn walk_resources(res: &PdfObject, source: u32, seen: &mut HashSet<(u32, i32)>, out: &mut Vec<FontInfo>) -> Result<(), CoreError> {
    if let Some(fonts) = internal(res.get_dict("Font"))? {
        if internal(fonts.is_dict())? {
            for item in internal(fonts.dict_iter())? {
                let (_, v) = internal(item)?;
                if internal(v.is_indirect())? && !seen.insert((source, internal(v.as_indirect())?)) {
                    continue;
                }
                if internal(v.is_dict())? {
                    out.push(font_info(&v)?);
                }
            }
        }
    }
    if let Some(xobjs) = internal(res.get_dict("XObject"))? {
        if internal(xobjs.is_dict())? {
            for item in internal(xobjs.dict_iter())? {
                let (_, v) = internal(item)?;
                if internal(v.is_indirect())? && !seen.insert((source, internal(v.as_indirect())?)) {
                    continue;
                }
                let form = internal(v.get_dict("Subtype"))?.and_then(|o| name_of(&o)).as_deref() == Some("Form");
                if let (true, Some(r)) = (form, internal(v.get_dict("Resources"))?) {
                    walk_resources(&r, source, seen, out)?;
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn fonts(ws: &Workspace) -> Result<Vec<FontInfo>, CoreError> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut pages = HashSet::new();
    for r in ws.list() {
        if !pages.insert((r.source, r.page)) {
            continue;
        }
        let doc = PdfDocument::try_from(ws.sources[r.source as usize].doc.inner.clone())
            .map_err(|_| CoreError::Internal("not a pdf".into()))?;
        let page = internal(doc.find_page(r.page as i32))?;
        if let Some(res) = internal(page.get_dict_inheritable("Resources"))? {
            walk_resources(&res, r.source, &mut seen, &mut out)?;
        }
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.name.cmp(&b.name)).then_with(|| a.kind.cmp(&b.kind)));
    out.dedup_by(|a, b| a.name == b.name && a.kind == b.kind);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::parse_pdf_date;

    #[test]
    fn pdf_date_parsing() {
        assert_eq!(parse_pdf_date("D:20261014094200+03'00'").as_deref(), Some("2026-10-14T09:42:00+03:00"));
        assert_eq!(parse_pdf_date("D:20261014094200Z").as_deref(), Some("2026-10-14T09:42:00Z"));
        assert_eq!(parse_pdf_date("D:2026").as_deref(), Some("2026-01-01T00:00:00"));
        assert_eq!(parse_pdf_date("dün"), None);
    }
}
