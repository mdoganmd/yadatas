//! Motor yükseltmesinden önce ve sonra çıktıyı kaydeden döküm aracı; iki döküm `scripts/surum-karsilastir.py` ile karşılaştırılır.
//!
//! `surum_dokumu [--git] [--anonim] <çıktı klasörü> <girdi klasörleri…>`
//! `--git`: yalnız git'in izlediği dosyalar. `--anonim`: çıktı adları dosya adı yerine sıra numarası (kişisel dosyalar).
//! Ekrana belge metni ve dosya adı yazılmaz; yalnız sayılar.

use pdf_core::export_text::{export_pdfs, ExportFileOutcome, TextExport};
use pdf_core::md_pdf::{convert_markdown, MdFileOutcome, PageSetup};
use pdf_core::udf::{convert_udf, UdfFileOutcome};
use pdf_core::{batch_compress::PdfInput, CoreError, DocWorker, Document};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Instant;

const RENDER_PAGES: u32 = 30;
const SCALE: f32 = 100.0 / 72.0;
const MAX_HITS: usize = 10_000;

fn code(e: &CoreError) -> String {
    format!("{e:?}")
}

fn fnv(data: &[u8]) -> String {
    let h = data.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    format!("{h:016x}")
}

/// İlk, orta ve son sıradaki (en az 4 harfli, yinelenmeyen) sözcük.
fn search_words(pages: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let words: Vec<&str> = pages
        .iter()
        .flat_map(|p| p.split(|c: char| !c.is_alphabetic()))
        .filter(|w| w.chars().count() >= 4 && seen.insert(*w))
        .collect();
    let mut picked: Vec<String> = Vec::new();
    for i in [0, words.len() / 2, words.len().saturating_sub(1)] {
        if let Some(w) = words.get(i) {
            if !picked.iter().any(|p| p == w) {
                picked.push(w.to_string());
            }
        }
    }
    picked
}

fn render(doc: &Document, index: u32, out: &Path) -> Value {
    match doc.render_page(index, SCALE) {
        Ok(p) => {
            let file = format!("sayfa-{:03}.png", index + 1);
            let rgb: Vec<u8> = p.rgba.chunks(4).flat_map(|c| [c[0], c[1], c[2]]).collect();
            let digest = fnv(&rgb);
            image::RgbImage::from_raw(p.width, p.height, rgb).expect("boyut").save(out.join(&file)).expect("png yazılamadı");
            json!({"file": file, "digest": digest, "width": p.width, "height": p.height,
                "downscaled": p.downscaled, "fontSubstituted": p.font_substituted})
        }
        Err(e) => json!({"error": code(&e)}),
    }
}

fn dump_pdf(path: &Path, out: &Path) -> Value {
    let (doc, worker) = match Document::open(path, None).and_then(|d| Ok((d, DocWorker::spawn(path.to_owned(), None)?))) {
        Ok(v) => v,
        Err(e) => return json!({"opened": false, "error": code(&e)}),
    };
    let count = doc.page_count();
    let mut texts = Vec::new();
    let mut pages = Vec::new();
    for i in 0..count {
        let text = worker.page_text(i).map(|lines| {
            lines.iter().map(|l| l.chars.iter().map(|c| c.c).collect::<String>()).collect::<Vec<_>>().join("\n")
        });
        let mut page = match doc.page_size(i) {
            Ok(s) => json!({"width": s.width, "height": s.height}),
            Err(e) => json!({"sizeError": code(&e)}),
        };
        match text {
            Ok(t) => {
                page["text"] = json!(t);
                texts.push(t);
            }
            Err(e) => page["textError"] = json!(code(&e)),
        }
        if i < RENDER_PAGES {
            page["render"] = render(&doc, i, out);
        }
        pages.push(page);
    }
    let search: Vec<Value> = search_words(&texts)
        .into_iter()
        .map(|w| {
            let (mut hits, mut errors) = (0usize, 0u32);
            for i in 0..count {
                match doc.search_page(i, &w, MAX_HITS) {
                    Ok(h) => hits += h.len(),
                    Err(_) => errors += 1,
                }
            }
            json!({"word": w, "count": hits, "errorPages": errors})
        })
        .collect();
    json!({"opened": true, "pageCount": count, "renderedPages": count.min(RENDER_PAGES),
        "renderCapped": count > RENDER_PAGES, "pages": pages, "search": search})
}

/// Word'ün düz metni: paragraf sonu satır, yalnız `w:t` içerikleri.
fn docx_summary(path: &Path) -> Value {
    let read = || -> Result<Value, mupdf::Error> {
        let archive = mupdf::archive::Archive::open(path.to_str().expect("utf-8 yol"))?;
        let names = archive.names()?;
        let xml = String::from_utf8_lossy(&archive.read("word/document.xml")?).into_owned();
        let mut text = String::new();
        for piece in xml.split('<') {
            let (tag, rest) = piece.split_once('>').unwrap_or(("", piece));
            if tag == "/w:p" {
                text.push('\n');
            }
            if tag == "w:t" || tag.starts_with("w:t ") {
                text.push_str(rest);
            }
        }
        let media = names.iter().filter(|n| n.starts_with("word/media/")).count();
        Ok(json!({"text": text, "media": media}))
    };
    read().unwrap_or_else(|_| json!({"error": "docx okunamadı"}))
}

fn export(path: &Path, kind: TextExport, dir: &Path) -> Value {
    std::fs::create_dir_all(dir).expect("klasör");
    let input = PdfInput { path: path.to_owned(), password: None };
    let result = export_pdfs(vec![input], kind, Some(dir), None, &Arc::new(AtomicBool::new(false)), |_| {});
    match result.outcomes.first() {
        Some(ExportFileOutcome::Written { path, empty, failed_images, .. }) => {
            let mut summary = if kind == TextExport::Docx {
                docx_summary(path)
            } else {
                // Resimler çıktının yanındaki tek alt klasördedir.
                let media: usize = std::fs::read_dir(dir)
                    .expect("klasör")
                    .flatten()
                    .filter_map(|e| std::fs::read_dir(e.path()).ok())
                    .map(Iterator::count)
                    .sum();
                json!({"text": std::fs::read_to_string(path).expect("md okunamadı"), "media": media})
            };
            summary["empty"] = json!(empty);
            summary["failedImages"] = json!(failed_images);
            summary
        }
        Some(ExportFileOutcome::Failed(e)) => json!({"error": code(e)}),
        None => json!({"error": "sonuç yok"}),
    }
}

/// UDF / Markdown → PDF; dönen `Value` dönüşümün kendi bilgisidir.
fn convert(input: &Path, ext: &str, dir: &Path) -> (Value, Option<PathBuf>) {
    let cancel = Arc::new(AtomicBool::new(false));
    if ext == "udf" {
        return match convert_udf(vec![input.to_owned()], Some(dir), &cancel, |_| {}).outcomes.pop() {
            Some(UdfFileOutcome::Written { path, incomplete }) => (json!({"ok": true, "incomplete": incomplete}), Some(path)),
            Some(UdfFileOutcome::Failed(e)) => (json!({"error": code(&e)}), None),
            None => (json!({"error": "sonuç yok"}), None),
        };
    }
    match convert_markdown(vec![input.to_owned()], PageSetup::default(), Some(dir), &cancel, |_| {}).outcomes.pop() {
        Some(MdFileOutcome::Written { path, failed_images, web_images, decoded_1254, empty, overflowed_tables }) => (
            json!({"ok": true, "failedImages": failed_images, "webImages": web_images, "decoded1254": decoded_1254,
                "empty": empty, "overflowedTables": overflowed_tables}),
            Some(path),
        ),
        Some(MdFileOutcome::Failed(e)) => (json!({"error": code(&e)}), None),
        None => (json!({"error": "sonuç yok"}), None),
    }
}

fn dump_file(input: &Path, ext: &str, out: &Path) -> Value {
    std::fs::create_dir_all(out).expect("klasör");
    if ext == "pdf" {
        let mut v = dump_pdf(input, out);
        v["docx"] = export(input, TextExport::Docx, &out.join("docx"));
        v["markdown"] = export(input, TextExport::Markdown { strip_headers: false }, &out.join("md"));
        return v;
    }
    let dir = out.join("pdf");
    std::fs::create_dir_all(&dir).expect("klasör");
    let (conversion, pdf) = convert(input, ext, &dir);
    let mut v = json!({"conversion": conversion});
    if let Some(pdf) = pdf {
        v["pdf"] = dump_pdf(&pdf, &dir);
    }
    v
}

fn walk(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("girdi klasörü okunamadı").flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk(&path, found);
        } else {
            found.push(path);
        }
    }
}

fn tracked(dir: &Path) -> Vec<PathBuf> {
    let out = std::process::Command::new("git").arg("-C").arg(dir).args(["ls-files", "-z"]).output().expect("git çalışmadı");
    assert!(out.status.success(), "git ls-files başarısız");
    String::from_utf8(out.stdout).expect("utf-8").split('\0').filter(|s| !s.is_empty()).map(|s| dir.join(s)).collect()
}

fn count_errors(v: &Value, errors: &mut BTreeMap<String, u32>) {
    match v {
        Value::Object(map) => {
            for (key, value) in map {
                match value.as_str() {
                    Some(s) if matches!(key.as_str(), "error" | "textError" | "sizeError") => *errors.entry(s.to_owned()).or_default() += 1,
                    _ => count_errors(value, errors),
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|i| count_errors(i, errors)),
        _ => {}
    }
}

fn main() {
    let (flags, args): (Vec<String>, Vec<String>) = std::env::args().skip(1).partition(|a| a.starts_with("--"));
    if args.len() < 2 || flags.iter().any(|f| f != "--git" && f != "--anonim") {
        eprintln!("kullanım: surum_dokumu [--git] [--anonim] <çıktı klasörü> <girdi klasörleri…>");
        std::process::exit(2);
    }
    let (git, anonymous) = (flags.iter().any(|f| f == "--git"), flags.iter().any(|f| f == "--anonim"));
    let out = PathBuf::from(&args[0]);
    // Eski bir döküm üzerine yazılmaz: artık dosyalar karşılaştırmayı bozar.
    if std::fs::read_dir(&out).is_ok_and(|d| d.flatten().any(|e| e.path().is_dir())) {
        eprintln!("çıktı klasöründe önceki bir döküm var; boş bir klasör verin");
        std::process::exit(2);
    }
    std::fs::create_dir_all(&out).expect("çıktı klasörü");
    // Uygulamanın açılışta yaptığı gibi: gömülü olmayan yazı tipleri Windows'tan.
    pdf_core::install_font_loader();

    let mut files: Vec<(String, PathBuf, String)> = Vec::new();
    let mut skipped = 0;
    for root in args[1..].iter().map(PathBuf::from) {
        let mut found = Vec::new();
        if git {
            found = tracked(&root);
        } else {
            walk(&root, &mut found);
        }
        for path in found {
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
            if !matches!(ext.as_str(), "pdf" | "udf" | "md") {
                skipped += 1;
                continue;
            }
            let relative = path.strip_prefix(&root).expect("kök dışında").to_string_lossy().replace('\\', "/");
            files.push((relative, path, ext));
        }
    }
    files.sort();

    let mut names = HashSet::new();
    let mut times = BTreeMap::new();
    let mut errors = BTreeMap::new();
    let (mut pages, mut images) = (0u64, 0u64);
    for (n, (relative, path, ext)) in files.iter().enumerate() {
        let safe: String = if anonymous {
            format!("dosya-{:03}.{ext}", n + 1)
        } else {
            relative.chars().map(|c| if c.is_alphanumeric() || matches!(c, '.' | '-') { c } else { '_' }).collect()
        };
        let mut name = safe.clone();
        let mut k = 2;
        while !names.insert(name.to_lowercase()) {
            name = format!("{safe}~{k}");
            k += 1;
        }
        let start = Instant::now();
        let dir = out.join(&name);
        // Bir dosyadaki panik de koşuyu durdurmaz.
        let value = std::panic::catch_unwind(|| dump_file(path, ext, &dir)).unwrap_or_else(|_| json!({"error": "panic"}));
        times.insert(name, start.elapsed().as_millis() as u64);
        let pdf = if ext == "pdf" { &value } else { &value["pdf"] };
        pages += pdf["pageCount"].as_u64().unwrap_or(0);
        images += pdf["renderedPages"].as_u64().unwrap_or(0);
        count_errors(&value, &mut errors);
        std::fs::create_dir_all(&dir).expect("klasör");
        std::fs::write(dir.join("belge.json"), serde_json::to_vec_pretty(&value).expect("json")).expect("json yazılamadı");
    }
    let total: u64 = times.values().sum();
    std::fs::write(out.join("sureler.json"), serde_json::to_vec_pretty(&times).expect("json")).expect("süreler yazılamadı");
    println!(
        "motor {} · dosya {} · atlanan {skipped} · sayfa {pages} · görüntü {images} · süre {:.1} sn",
        pdf_core::mupdf_version(),
        files.len(),
        total as f64 / 1000.0
    );
    println!("hata kodları: {errors:?}");
}
