use pdf_core::{is_allowed_external, CoreError, Document, LinkTarget};
use std::path::PathBuf;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures").join(name)
}

#[test]
fn search_continues_past_broken_page() {
    let w = pdf_core::DocWorker::spawn(fixture("broken_page.pdf"), None).unwrap();
    let hits = w.search("Kırık deneme", 0, 3, 10).unwrap();
    assert_eq!(hits.iter().map(|h| h.page).collect::<Vec<_>>(), vec![0, 2]);
}

#[test] fn finds_case_insensitively_with_page_relative_rects() {
    let d = Document::open(&fixture("small.pdf"), None).unwrap();
    let hits = d.search_page(0, "AHMET", 100).unwrap();
    assert_eq!(hits.len(), 1);
    let r = hits[0][0];
    assert!(r.x > 72.0 && r.x < 160.0 && r.w > 15.0 && r.w < 60.0, "{r:?}");
    assert!(r.y > 85.0 && r.y < 100.0 && r.y + r.h > 98.0 && r.y + r.h < 106.0, "{r:?}");   // satır taban çizgisi 100 pt
}
#[test] fn phrase_with_space_is_one_hit() { assert_eq!(Document::open(&fixture("small.pdf"), None).unwrap().search_page(0, "Ahmet Yilmaz", 100).unwrap().len(), 1); }
#[test] fn empty_or_missing_needle() {
    let d = Document::open(&fixture("small.pdf"), None).unwrap();
    assert!(d.search_page(0, "", 100).unwrap().is_empty()); assert!(d.search_page(0, "   ", 100).unwrap().is_empty());
    assert!(d.search_page(0, "yokboylebirsey", 100).unwrap().is_empty());
    assert!(matches!(d.search_page(2, "a", 100), Err(CoreError::PageOutOfRange)));
}
#[test] fn max_hits_caps_a_page() { assert_eq!(Document::open(&fixture("report.pdf"), None).unwrap().search_page(0, "lorem", 2).unwrap().len(), 2); }
#[test] fn rotated_hits_are_inside_the_rotated_page() {
    let d = Document::open(&fixture("rotated.pdf"), None).unwrap();
    let r = d.search_page(0, "Dondurulmus", 10).unwrap()[0][0];
    assert!(r.x >= 0.0 && r.y >= 0.0 && r.x + r.w <= 842.5 && r.y + r.h <= 595.5, "{r:?}");
}
#[test] fn only_web_and_mail_links_reach_the_ui() {
    let mut l = Document::open(&fixture("links.pdf"), None).unwrap().links(0).unwrap();
    l.sort_by(|a, b| a.rect.y.total_cmp(&b.rect.y));
    assert_eq!(l.iter().map(|x| x.target.clone()).collect::<Vec<_>>(),
        vec![LinkTarget::Uri("https://example.com/".into()), LinkTarget::Uri("mailto:kisi@example.com".into()), LinkTarget::Page(1)]);
    let r = l[0].rect; assert!((r.x - 72.0).abs() < 0.5 && (r.y - 100.0).abs() < 0.5 && (r.w - 200.0).abs() < 0.5 && (r.h - 20.0).abs() < 0.5);
}
#[test] fn external_allow_list() {
    for ok in ["https://a.b/c", "HTTP://x.y", "mailto:a@b.c"] { assert!(is_allowed_external(ok), "{ok}"); }
    let long = format!("https://a.b/{}", "x".repeat(2040));
    for bad in ["", "file:///C:/x.exe", "javascript:alert(1)", "calc.exe", "https://a b", "https://x\n", "ftp://a", "\u{7f}https://a", long.as_str(),
        "https://a.b/\u{202E}gpj.exe", "https://a.b/\u{2066}x", "https://a.b/\u{2069}", "https://a.b/\u{200E}", "https://a.b/\u{200F}", "https://a.b/\u{202A}"] {
        assert!(!is_allowed_external(bad), "{bad:?}");
    }
}
#[test] fn broken_named_destinations_are_dropped_without_panic() {
    // Elle yazılmış küçük PDF (xref yok; MuPDF onarır): bozuk/var olmayan hedefler ve geçerli bir dış bağlantı.
    let pdf = "%PDF-1.4\n\
1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n\
2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n\
3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]/Annots[4 0 R 6 0 R 10 0 R 11 0 R 12 0 R 13 0 R 14 0 R 15 0 R 16 0 R 17 0 R 18 0 R 19 0 R 20 0 R]>>endobj\n\
4 0 obj<</Type/Annot/Subtype/Link/Rect[10 10 50 30]/A<</S/GoTo/D(nosuchname)>>>>endobj\n\
5 0 obj<</Type/Annot/Subtype/Link/Rect[10 40 50 60]/Dest[999 0 R/Fit]>>endobj\n\
6 0 obj<</Type/Annot/Subtype/Link/Rect[10 70 50 90]/A<</S/URI/URI(https://example.com/)>>>>endobj\n\
10 0 obj<</Type/Annot/Subtype/Link/Rect[10 10 50 13]/Dest[(x)]>>endobj
\n11 0 obj<</Type/Annot/Subtype/Link/Rect[10 15 50 18]/Dest 5>>endobj
\n12 0 obj<</Type/Annot/Subtype/Link/Rect[10 20 50 23]/A<</S/GoTo/D[1 2 3]>>>>endobj
\n13 0 obj<</Type/Annot/Subtype/Link/Rect[10 25 50 28]/A<</S/GoTo/D<<>>>>>>endobj
\n14 0 obj<</Type/Annot/Subtype/Link/Rect[10 30 50 33]/A<</S/GoTo>>>>endobj
\n15 0 obj<</Type/Annot/Subtype/Link/Rect[10 35 50 38]/A<</S/GoToR/F(x.pdf)/D(n)>>>>endobj
\n16 0 obj<</Type/Annot/Subtype/Link/Rect[10 40 50 43]/A<</S/URI/URI(#nameddest=x)>>>>endobj
\n17 0 obj<</Type/Annot/Subtype/Link/Rect[10 45 50 48]/A<</S/URI/URI(#page=99999999999)>>>>endobj
\n18 0 obj<</Type/Annot/Subtype/Link/Rect[10 50 50 53]/A<</S/GoTo/D(#page=abc)>>>>endobj
\n19 0 obj<</Type/Annot/Subtype/Link/Rect[10 55 50 58]/A<</S/URI/URI(file.pdf#page=2)>>>>endobj
\n20 0 obj<</Type/Annot/Subtype/Link/Rect[10 60 50 63]/Dest[3 0 R/Fit]>>endobj
\ntrailer<</Root 1 0 R/Size 30>>\n%%EOF\n";
    let path = std::env::temp_dir().join(format!("broken_dest_{}.pdf", std::process::id()));
    std::fs::write(&path, pdf).unwrap();
    let d = Document::open(&path, None).unwrap();
    let links = d.links(0).unwrap();
    // MuPDF bu girdileri hata saymaz (bozuk hedef Sayfa 0'a ya da hedefsiz kalır); hata dalı denemelerle üretilemedi, test panik olmadığını ve yalnız güvenli hedeflerin çıktığını sabitler.
    assert!(links.iter().any(|l| l.target == LinkTarget::Uri("https://example.com/".into())));
    assert!(links.iter().all(|l| matches!(&l.target, LinkTarget::Page(0)) || l.target == LinkTarget::Uri("https://example.com/".into())), "{links:?}");
    d.render_page(0, 1.0).unwrap(); // belge hâlâ kullanılabilir
    drop(d); // Windows'ta açık dosya silinemez
    let _ = std::fs::remove_file(&path);
}
#[test] fn hit_and_link_rects_are_relative_to_a_page_box_with_a_nonzero_origin() {
    // MediaBox [50 50 250 250]: mutlak (60,100) noktasındaki metin ve [60 200 100 220] bağlantısı kutuya göre x=10 ve (250-100)=150 / (250-220)=30 olmalı.
    let content = "BT /F1 12 Tf 60 100 Td (Konum) Tj ET";
    let pdf = format!("%PDF-1.4\n\
1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n\
2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n\
3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[50 50 250 250]/Contents 4 0 R/Resources<</Font<</F1 5 0 R>>>>/Annots[6 0 R]>>endobj\n\
4 0 obj<</Length {}>>stream\n{content}\nendstream endobj\n\
5 0 obj<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>endobj\n\
6 0 obj<</Type/Annot/Subtype/Link/Rect[60 200 100 220]/A<</S/URI/URI(https://example.com/)>>>>endobj\n\
trailer<</Root 1 0 R/Size 7>>\n%%EOF\n", content.len());
    let path = std::env::temp_dir().join(format!("page_origin_{}.pdf", std::process::id()));
    std::fs::write(&path, pdf).unwrap();
    let d = Document::open(&path, None).unwrap();
    let hit = d.search_page(0, "Konum", 10).unwrap()[0][0];
    let link = d.links(0).unwrap()[0].rect;
    drop(d); // Windows'ta açık dosya silinemez
    let _ = std::fs::remove_file(&path);
    assert!((hit.x - 60.0 + 50.0).abs() < 1.0 && hit.y > 130.0 && hit.y + hit.h < 160.0, "{hit:?}");
    assert!((link.x - 10.0).abs() < 0.5 && (link.y - 30.0).abs() < 0.5 && (link.w - 40.0).abs() < 0.5 && (link.h - 20.0).abs() < 0.5, "{link:?}");
}
