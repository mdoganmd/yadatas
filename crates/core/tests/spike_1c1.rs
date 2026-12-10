//! 1C-1 spikes: replace-while-open, keep-encryption clean write, outline remap after reorder.
use mupdf::pdf::document::{Encryption, PdfWriteOptions};
use mupdf::pdf::PdfDocument;
use mupdf::{Colorspace, Document, Matrix, Outline, PageSelection, TextPageFlags};
use std::path::{Path, PathBuf};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures").join(name)
}

fn tmpdir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("spike_1c1_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

fn text(doc: &Document, i: i32) -> String {
    doc.load_page(i).unwrap().to_text_page(TextPageFlags::empty()).unwrap().to_text().unwrap()
}

fn render(doc: &Document, i: i32) -> bool {
    let cs = Colorspace::device_rgb();
    doc.load_page(i).unwrap().to_pixmap(&Matrix::IDENTITY, &cs, false, true).is_ok()
}

fn texts(doc: &Document) -> Vec<String> {
    (0..doc.page_count().unwrap()).map(|i| text(doc, i).trim().to_string()).collect()
}

#[test]
fn fixtures_open() {
    let o = Document::open(s(&fixture("outline.pdf"))).unwrap();
    assert_eq!(o.page_count().unwrap(), 6);
    assert!(text(&o, 0).contains("Sayfa 1 i"));
    assert_eq!(o.outlines().unwrap().len(), 3);
    let sg = PdfDocument::open(s(&fixture("signed.pdf"))).unwrap();
    assert_eq!(sg.page_count().unwrap(), 2);
    assert!(sg.catalog().unwrap().get_dict("AcroForm").unwrap().is_some());
    let mut e = Document::open(s(&fixture("encrypted_outline.pdf"))).unwrap();
    assert!(e.needs_password().unwrap());
    assert!(e.authenticate("test123").unwrap());
    assert_eq!(e.page_count().unwrap(), 6);
}

/// Deneme A: Windows'ta açık dosyanın üzerine rename.
#[test]
fn replace_while_open() {
    let d = tmpdir("a");
    let target = d.join("hedef.pdf");
    let other = d.join("yeni.pdf");
    std::fs::copy(fixture("outline.pdf"), &target).unwrap();
    std::fs::copy(fixture("small.pdf"), &other).unwrap();

    let doc = Document::open(s(&target)).unwrap();
    assert!(render(&doc, 0));
    let direct = std::fs::rename(&other, &target);
    println!("A direct rename while open: {direct:?}");
    if direct.is_ok() {
        println!("A open doc still renders page 1: {}", render(&doc, 1));
        drop(doc);
        assert_eq!(Document::open(s(&target)).unwrap().page_count().unwrap(), 2);
    } else {
        // ikinci yol: düşür -> rename -> yeniden aç
        drop(doc);
        std::fs::rename(&other, &target).unwrap();
        assert_eq!(Document::open(s(&target)).unwrap().page_count().unwrap(), 2);
    }
    std::fs::remove_dir_all(&d).unwrap();
}

/// Deneme B: şifreyi koruyarak temiz yazım.
#[test]
fn keep_encryption_clean_write() {
    let d = tmpdir("b");
    let out = d.join("cikti.pdf");
    let mut doc = PdfDocument::open(s(&fixture("encrypted_outline.pdf"))).unwrap();
    assert!(doc.needs_password().unwrap());
    assert!(doc.authenticate("test123").unwrap());
    let perms = doc.permissions();
    let small = PdfDocument::open(s(&fixture("small.pdf"))).unwrap();
    doc.insert_pdf(
        &small,
        mupdf::InsertPdfOptions { source_pages: PageSelection::Pages(vec![0]), ..Default::default() },
    )
    .unwrap();
    doc.delete_pages(PageSelection::Pages(vec![1])).unwrap();
    doc.load_pdf_page(0).unwrap().set_rotation(90).unwrap();

    let mut o = PdfWriteOptions::default();
    o.set_encryption(Encryption::Keep).set_garbage_level(4).set_compress(true).set_incremental(false);
    doc.save_with_options(s(&out), o).unwrap();

    let mut r = PdfDocument::open(s(&out)).unwrap();
    assert!(r.needs_password().unwrap(), "must still need a password");
    assert!(!r.authenticate("").unwrap());
    assert!(!r.authenticate("yanlis").unwrap());
    assert!(r.authenticate("test123").unwrap());
    assert_eq!(r.permissions().bits(), perms.bits());
    assert_eq!(r.page_count().unwrap(), 6);
    let t = texts(&r);
    for (i, want) in ["Sayfa 1 i", "Sayfa 3 i", "Sayfa 4 i", "Sayfa 5 i", "Sayfa 6 i", "Sayin Ahmet"].iter().enumerate() {
        assert!(t[i].contains(want), "page {i}: {:?}", t[i]);
    }
    assert_eq!(r.load_pdf_page(0).unwrap().rotation().unwrap(), 90);
    drop(r);
    std::fs::remove_dir_all(&d).unwrap();
}

fn flat(doc: &Document) -> Vec<(String, Option<u32>)> {
    doc.outlines().unwrap().iter().map(|o| (o.title.clone(), o.dest.map(|d| d.loc.page_number))).collect()
}

fn link_target(doc: &Document, page: i32) -> Vec<Option<u32>> {
    doc.load_page(page).unwrap().links().unwrap().map(|l| l.dest.map(|d| d.loc.page_number)).collect()
}

fn save_reopen(doc: &PdfDocument, d: &Path, name: &str) -> Document {
    let p = d.join(name);
    let mut o = PdfWriteOptions::default();
    o.set_garbage_level(0);
    doc.save_with_options(s(&p), o).unwrap();
    Document::open(s(&p)).unwrap()
}

/// Elle yeniden kurma: sil + move_page + set_outlines (özgün yer imlerinden eşleme).
fn manual(order: &[usize]) -> PdfDocument {
    let mut doc = PdfDocument::open(s(&fixture("outline.pdf"))).unwrap();
    let old = doc.outlines().unwrap();
    let n = doc.page_count().unwrap() as usize;
    let drop_list: Vec<usize> = (0..n).filter(|p| !order.contains(p)).collect();
    let mut cur: Vec<usize> = (0..n).collect(); // şimdiki sıradaki özgün indeksler
    if !drop_list.is_empty() {
        doc.delete_pages(PageSelection::Pages(drop_list.clone())).unwrap();
        cur.retain(|p| !drop_list.contains(p));
    }
    for (target, &want) in order.iter().enumerate() {
        let from = cur.iter().position(|&p| p == want).unwrap();
        if from != target {
            doc.move_page(from, target).unwrap();
            let v = cur.remove(from);
            cur.insert(target, v);
        }
    }
    let remapped: Vec<Outline> = old
        .into_iter()
        .filter_map(|mut o| {
            let mut dest = o.dest?;
            let new = order.iter().position(|&p| p as u32 == dest.loc.page_number)?;
            dest.loc.page_number = new as u32;
            o.dest = Some(dest);
            Some(o)
        })
        .collect();
    doc.set_outlines(&remapped).unwrap();
    doc
}

fn check_order(r: &Document, order: &[usize]) {
    let t = texts(r);
    for (i, &p) in order.iter().enumerate() {
        assert!(t[i].contains(&format!("Sayfa {} i", p + 1)), "page {i}: {:?}", t[i]);
    }
}

/// Deneme C: sıra [5,0,1,3,4] (özgün indeks 2 = "Sayfa 3" silinir), iki yol.
#[test]
fn outline_after_reorder() {
    let d = tmpdir("c");
    let order = [5usize, 0, 1, 3, 4];
    let want_outline = vec![("Bölüm 2".to_string(), Some(2)), ("Bölüm 4".to_string(), Some(3)), ("Bölüm 6".to_string(), Some(0))];

    // elle
    let b = manual(&order);
    let rb = save_reopen(&b, &d, "ii.pdf");
    check_order(&rb, &order);
    println!("C(ii) manual: pages={} outline={:?} link(new page 1)={:?}", rb.page_count().unwrap(), flat(&rb), link_target(&rb, 1));
    assert_eq!(flat(&rb), want_outline);
    assert_eq!(link_target(&rb, 1), vec![Some(4)]);

    // ek: silinen sayfaya giden yer imi düşmeli (özgün indeks 1 = "Bölüm 2" hedefi silinir)
    let order2 = [5usize, 0, 2, 3, 4];
    let rb2 = save_reopen(&manual(&order2), &d, "ii2.pdf");
    println!("C(ii) drop-target: outline={:?} link={:?}", flat(&rb2), link_target(&rb2, 1));
    assert_eq!(flat(&rb2), vec![("Bölüm 4".to_string(), Some(3)), ("Bölüm 6".to_string(), Some(0))]);
    drop((rb, rb2)); // açık tanıtıcılar klasör silmeyi engeller
    std::fs::remove_dir_all(&d).unwrap();
}

/// Imza algılama: sayfaların widget'larında tür Signature olup `is_signed()` doğru olan var mı.
fn has_signed_signature(path: &Path) -> bool {
    let doc = PdfDocument::open(s(path)).unwrap();
    (0..doc.page_count().unwrap()).any(|i| {
        doc.load_pdf_page(i).unwrap().widgets().any(|w| {
            matches!(w.r#type(), Ok(mupdf::WidgetType::Signature)) && w.is_signed().unwrap_or(false)
        })
    })
}

#[test]
fn signed_detection() {
    assert!(has_signed_signature(&fixture("signed.pdf")));
    assert!(!has_signed_signature(&fixture("report.pdf")));
    assert!(!has_signed_signature(&fixture("small.pdf")));
}
