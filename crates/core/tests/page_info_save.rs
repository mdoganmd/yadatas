use mupdf::pdf::{PdfDocument, PdfObject};
use pdf_core::{
    Anchor, CompressLevel, CoreError, DocWorker, FieldValue, FontName, Keep, Mark, MarkOp,
    PageInfo, Placement, PointPt, SaveOptions, SaveTarget, Scope, Security, TextStyle, Watermark,
    WatermarkContent,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "yadatas-page-info-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn watermark() -> PageInfo {
    PageInfo {
        watermark: Some(Watermark {
            content: WatermarkContent::Text {
                text: "Yadatas Test Watermark".into(),
                style: TextStyle {
                    font: FontName::Arial,
                    size_pt: 28.,
                    color: [180, 20, 40],
                },
                opacity: 0.5,
                angle_deg: 0.,
            },
            anchor: Anchor::Grid(4),
            placement: Placement::Front,
            scope: Scope::All,
            keep: Keep::Removable,
        }),
        ..PageInfo::default()
    }
}

fn document(path: &Path, pages: usize) {
    let mut pdf = PdfDocument::new();
    for _ in 0..pages {
        pdf.new_page((400., 400.)).unwrap();
    }
    pdf.save(path.to_str().unwrap()).unwrap();
}

fn contents(pdf: &PdfDocument, index: i32) -> Vec<u8> {
    let page = pdf.find_page(index).unwrap();
    let Some(content) = page.get_dict("Contents").unwrap() else {
        return Vec::new();
    };
    if content.is_array().unwrap() {
        content
            .array_iter()
            .unwrap()
            .flat_map(|stream| {
                let mut bytes = stream.unwrap().read_stream().unwrap();
                bytes.push(b' ');
                bytes
            })
            .collect()
    } else {
        content.read_stream().unwrap()
    }
}

fn block_count(path: &Path) -> usize {
    let pdf = PdfDocument::open(path.to_str().unwrap()).unwrap();
    contents(&pdf, 0)
        .split(|b| b.is_ascii_whitespace())
        .filter(|op| *op == b"BDC")
        .count()
}

#[test]
fn sloppy_marked_content_page_full_cycle() {
    let dir = TestDir::new();
    let source = dir.path().join("source.pdf");
    let output = dir.path().join("output.pdf");
    let second = dir.path().join("second.pdf");
    let merged = dir.path().join("merged.pdf");
    let mut pdf = PdfDocument::new();
    let mut page = pdf.new_page((400., 400.)).unwrap();
    page.insert_contents(
        &mut pdf,
        b"EMC /Span << /Lang (tr) >> BDC q 0 0 1 rg 25 25 30 30 re f Q 17\n",
        true,
    )
    .unwrap();
    pdf.save(source.to_str().unwrap()).unwrap();
    drop(pdf);
    document(&second, 1);
    let worker = open(&source);
    let original = worker.render_screen(0, 1., 0).unwrap().rgba;
    worker.set_page_info(watermark()).unwrap();
    let pending = worker.render_screen(0, 1., 0).unwrap().rgba;
    assert!(pending != original);
    save_as(&worker, &output);
    drop(worker);
    let worker = open(&output);
    assert_eq!(worker.page_info().unwrap(), watermark());
    assert!(worker.render_screen(0, 1., 0).unwrap().rgba == pending);
    worker.save(SaveTarget::Overwrite).unwrap();
    assert!(worker.render_screen(0, 1., 0).unwrap().rgba == pending);
    let saved = raster(&output);
    drop(worker);
    let worker = open(&output);
    let other = worker.add_source(second.clone(), None).unwrap();
    worker.merge(vec![0, other.source], merged.clone()).unwrap();
    let merged_worker = open(&merged);
    assert_eq!(merged_worker.page_info().unwrap(), PageInfo::default());
    assert!(raster(&merged) == saved);
    drop(merged_worker);
    worker.set_page_info(PageInfo::default()).unwrap();
    worker.save(SaveTarget::Overwrite).unwrap();
    assert!(worker.render_screen(0, 1., 0).unwrap().rgba == original);
    drop(worker);
    let worker = open(&output);
    let other = worker.add_source(second, None).unwrap();
    let final_merge = dir.path().join("merged-clean.pdf");
    worker
        .merge(vec![0, other.source], final_merge.clone())
        .unwrap();
    assert!(open(&final_merge).render_screen(0, 1., 0).unwrap().rgba == original);
}

fn open(path: &Path) -> DocWorker {
    DocWorker::spawn(path.to_owned(), None).unwrap()
}

fn raster(path: &Path) -> Vec<u8> {
    pdf_core::Document::open(path, None)
        .unwrap()
        .render_page(0, 1.)
        .unwrap()
        .rgba
}

#[test]
fn unterminated_text_array_page_full_cycle() {
    let dir = TestDir::new();
    let source = dir.path().join("source.pdf");
    let output = dir.path().join("output.pdf");
    let merged = dir.path().join("merged.pdf");
    let mut pdf = PdfDocument::new();
    let mut page = pdf.new_page((400., 400.)).unwrap();
    page.insert_contents(&mut pdf, b"BT [(bitmemis) 17\n", true)
        .unwrap();
    pdf.save(source.to_str().unwrap()).unwrap();
    drop(pdf);

    let worker = open(&source);
    let original = worker.render_screen(0, 1., 0).unwrap().rgba;
    let mut info = watermark();
    info.watermark.as_mut().unwrap().placement = Placement::Back;
    worker.set_page_info(info.clone()).unwrap();
    let pending = worker.render_screen(0, 1., 0).unwrap().rgba;
    assert!(pending != original);
    save_as(&worker, &output);
    drop(worker);

    let worker = open(&output);
    assert_eq!(worker.page_info().unwrap(), info);
    worker.save(SaveTarget::Overwrite).unwrap();
    assert!(worker.render_screen(0, 1., 0).unwrap().rgba == pending);
    let saved = raster(&output);
    assert!(saved != original);
    drop(worker);
    let worker = open(&output);
    let other = worker.add_source(source, None).unwrap();
    worker.merge(vec![0, other.source], merged.clone()).unwrap();
    assert_eq!(open(&merged).page_info().unwrap(), PageInfo::default());
    assert!(raster(&merged) == saved);
    worker.set_page_info(PageInfo::default()).unwrap();
    worker.save(SaveTarget::Overwrite).unwrap();
    assert!(worker.render_screen(0, 1., 0).unwrap().rgba == original);
}

fn save_as(worker: &DocWorker, path: &Path) {
    worker.save(SaveTarget::As(path.to_owned())).unwrap();
}

fn page_text(path: &Path) -> String {
    PdfDocument::open(path.to_str().unwrap())
        .unwrap()
        .load_page(0)
        .unwrap()
        .to_text_page(mupdf::TextPageFlags::empty())
        .unwrap()
        .to_text()
        .unwrap()
}

#[test]
fn removable_watermark_roundtrip_and_remove() {
    let dir = TestDir::new();
    let source = dir.path().join("source.pdf");
    let output = dir.path().join("output.pdf");
    document(&source, 1);
    let worker = open(&source);
    worker.set_page_info(watermark()).unwrap();
    save_as(&worker, &output);
    drop(worker);
    assert!(page_text(&output).contains("Yadatas Test Watermark"));
    let worker = open(&output);
    assert_eq!(worker.page_info().unwrap(), watermark());
    worker.set_page_info(PageInfo::default()).unwrap();
    worker.save(SaveTarget::Overwrite).unwrap();
    assert_eq!(page_text(&output), page_text(&source));
    let pdf = PdfDocument::open(output.to_str().unwrap()).unwrap();
    assert!(pdf
        .find_page(0)
        .unwrap()
        .get_dict("Resources")
        .unwrap()
        .unwrap()
        .get_dict("XObject")
        .unwrap()
        .is_none_or(|objects| objects.len().unwrap() == 0));
}

#[test]
fn baked_watermark_not_listed() {
    let dir = TestDir::new();
    let source = dir.path().join("source.pdf");
    let output = dir.path().join("output.pdf");
    document(&source, 1);
    let worker = open(&source);
    let mut info = watermark();
    info.watermark.as_mut().unwrap().keep = Keep::Baked;
    worker.set_page_info(info).unwrap();
    save_as(&worker, &output);
    assert_eq!(worker.page_info().unwrap(), PageInfo::default());
    assert_eq!(open(&output).page_info().unwrap(), PageInfo::default());
    assert_eq!(block_count(&output), 0);
    assert!(page_text(&output).contains("Yadatas Test Watermark"));
}

fn foreign() -> PageInfo {
    PageInfo {
        foreign_removal: true,
        ..PageInfo::default()
    }
}

fn artifact_fixture(path: &Path, nested: bool, layer: bool) {
    let mut pdf = PdfDocument::new();
    let mut page = pdf.new_page((400., 400.)).unwrap();
    let block = if layer {
        let ocg = pdf.add_optional_content_group("Watermark").unwrap();
        let name = page.register_optional_content_ref(&mut pdf, ocg).unwrap();
        format!("/OC {name} BDC q 1 0 0 rg 100 100 80 80 re f Q EMC")
    } else {
        let dict = pdf
            .new_object_from_str("<< /Subtype /Watermark >>")
            .unwrap();
        let property = pdf.add_object(&dict).unwrap();
        let mut properties = pdf.new_dict().unwrap();
        properties.dict_put("WM", property).unwrap();
        let mut resources = pdf.new_dict().unwrap();
        resources.dict_put("Properties", properties).unwrap();
        page.object().dict_put("Resources", resources).unwrap();
        let draw = "q 1 0 0 rg 100 100 80 80 re f Q";
        if nested {
            format!("/Artifact /WM BDC /Span << /Lang (tr) >> BDC {draw} EMC EMC")
        } else {
            format!("/Artifact /WM BDC {draw} EMC")
        }
    };
    let source =
        format!("q 0 0 0 rg 25 25 20 20 re f Q\n{block}\nq 0 0 1 rg 255 255 20 20 re f Q\n");
    page.insert_contents(&mut pdf, source.as_bytes(), true)
        .unwrap();
    pdf.save(path.to_str().unwrap()).unwrap();
}

fn assert_artifact_removed(nested: bool) {
    let dir = TestDir::new();
    let source = dir.path().join("watermark_acrobat.pdf");
    let output = dir.path().join("output.pdf");
    artifact_fixture(&source, nested, false);
    let worker = open(&source);
    let original = worker.render_screen(0, 1., 0).unwrap().rgba;
    worker.set_page_info(foreign()).unwrap();
    let pending = worker.render_screen(0, 1., 0).unwrap().rgba;
    assert!(original != pending);
    worker.undo().unwrap();
    assert!(original == worker.render_screen(0, 1., 0).unwrap().rgba);
    worker.redo().unwrap();
    save_as(&worker, &output);
    assert!(open(&output).render_screen(0, 1., 0).unwrap().rgba == pending);
    let pdf = PdfDocument::open(output.to_str().unwrap()).unwrap();
    let bytes = contents(&pdf, 0);
    let stream = String::from_utf8_lossy(&bytes);
    assert!(!stream.contains("/Artifact"));
    assert!(stream.contains("25 25 20 20 re"));
    assert!(stream.contains("255 255 20 20 re"));
}

#[test]
fn foreign_artifact_watermark_removed() {
    assert_artifact_removed(false);
}

#[test]
fn foreign_nested_artifact_removed_rest_intact() {
    assert_artifact_removed(true);
}

#[test]
fn foreign_annot_watermark_removed() {
    let dir = TestDir::new();
    let source = dir.path().join("watermark_annot.pdf");
    let output = dir.path().join("output.pdf");
    let mut pdf = PdfDocument::new();
    let page = pdf.new_page((400., 400.)).unwrap();
    let annot = pdf
        .new_object_from_str("<< /Type /Annot /Subtype /Watermark /Rect [10 10 100 60] >>")
        .unwrap();
    let mut annots = pdf.new_array().unwrap();
    annots.array_push(pdf.add_object(&annot).unwrap()).unwrap();
    page.object().dict_put("Annots", annots).unwrap();
    pdf.save(source.to_str().unwrap()).unwrap();
    let worker = open(&source);
    worker.set_page_info(foreign()).unwrap();
    save_as(&worker, &output);
    let pdf = PdfDocument::open(output.to_str().unwrap()).unwrap();
    assert!(pdf
        .find_page(0)
        .unwrap()
        .get_dict("Annots")
        .unwrap()
        .is_none_or(|items| items.len().unwrap() == 0));
}

#[test]
fn foreign_unknown_reports_not_found() {
    let dir = TestDir::new();
    let source = dir.path().join("source.pdf");
    document(&source, 1);
    let worker = open(&source);
    assert_eq!(
        worker.set_page_info(foreign()).unwrap_err(),
        pdf_core::CoreError::ForeignWatermarkNotFound
    );
    assert_eq!(worker.page_info().unwrap(), PageInfo::default());
}

#[test]
fn foreign_named_layer_not_removed() {
    let dir = TestDir::new();
    let source = dir.path().join("source.pdf");
    let output = dir.path().join("output.pdf");
    artifact_fixture(&source, false, true);
    let worker = open(&source);
    assert_eq!(
        worker.set_page_info(foreign()).unwrap_err(),
        pdf_core::CoreError::ForeignWatermarkNotFound
    );
    save_as(&worker, &output);
    assert_eq!(block_count(&output), 1);
}

#[test]
fn foreign_artifact_in_form_xobject_kept() {
    let dir = TestDir::new();
    let source = dir.path().join("source.pdf");
    let output = dir.path().join("output.pdf");
    let mut pdf = PdfDocument::new();
    let form = pdf
        .new_object_from_str("<< /Type /XObject /Subtype /Form /BBox [0 0 400 400] >>")
        .unwrap();
    let stream = mupdf::Buffer::from_bytes(
        b"/Artifact << /Subtype /Watermark >> BDC 1 0 0 rg 100 100 80 80 re f EMC",
    )
    .unwrap();
    let form = pdf.add_stream(&stream, Some(&form), false).unwrap();
    for _ in 0..2 {
        let mut page = pdf.new_page((400., 400.)).unwrap();
        let mut xobjects = pdf.new_dict().unwrap();
        xobjects.dict_put("WM", form.clone()).unwrap();
        let mut resources = pdf.new_dict().unwrap();
        resources.dict_put("XObject", xobjects).unwrap();
        page.object().dict_put("Resources", resources).unwrap();
        page.insert_contents(&mut pdf, b"/WM Do", true).unwrap();
    }
    pdf.save(source.to_str().unwrap()).unwrap();
    drop(pdf);
    let worker = open(&source);
    assert_eq!(
        worker.set_page_info(foreign()).unwrap_err(),
        pdf_core::CoreError::ForeignWatermarkNotFound
    );
    save_as(&worker, &output);
    let original = open(&source);
    let reopened = open(&output);
    for index in 0..2 {
        let rgba = reopened.render_screen(index, 1., 0).unwrap().rgba;
        assert!(rgba.chunks_exact(4).any(|pixel| pixel == [255, 0, 0, 255]));
        assert!(rgba == original.render_screen(index, 1., 0).unwrap().rgba);
    }
}

#[test]
fn split_and_recovery_carry_page_info() {
    let dir = TestDir::new();
    let source = dir.path().join("source.pdf");
    let recovery = dir.path().join("recovery.pdf");
    document(&source, 3);
    let worker = open(&source);
    worker.set_page_info(watermark()).unwrap();
    let report = worker.split(vec![vec![1]], dir.path().to_owned(), "split".into());
    assert!(report.failed.is_none(), "{:?}", report.failed);
    assert_eq!(open(&report.written[0]).page_info().unwrap(), watermark());
    worker.write_recovery(recovery.clone()).unwrap();
    assert_eq!(open(&recovery).page_info().unwrap(), watermark());
}

#[test]
fn split_freezes_visible_numbers() {
    let dir = TestDir::new();
    let source = dir.path().join("source.pdf");
    document(&source, 9);
    let worker = open(&source);
    let pdf_core::WatermarkContent::Text { style, .. } = watermark().watermark.unwrap().content
    else {
        unreachable!()
    };
    worker
        .set_page_info(PageInfo {
            numbers: Some(pdf_core::PageNumbers {
                format: pdf_core::NumberFormat::OfTotal,
                slot: pdf_core::Slot::BottomRight,
                start: 1,
                style,
                scope: Scope::All,
                keep: Keep::Removable,
            }),
            ..PageInfo::default()
        })
        .unwrap();
    let report = worker.split(vec![vec![2]], dir.path().to_owned(), "split".into());
    assert!(report.failed.is_none(), "{:?}", report.failed);
    assert!(page_text(&report.written[0]).contains("3 / 9"));
    assert_eq!(
        open(&report.written[0]).page_info().unwrap(),
        PageInfo::default()
    );
}

#[test]
fn split_bakes_counter_header_footer() {
    let dir = TestDir::new();
    let source = dir.path().join("source.pdf");
    document(&source, 9);
    let worker = open(&source);
    let mut info = watermark();
    let WatermarkContent::Text { style, .. } = info.watermark.as_ref().unwrap().content else {
        unreachable!()
    };
    for (text, visible, has_counter) in [
        ("{page} / {total}", "3 / 9", true),
        ("Sayfa {page}", "Sayfa 3", true),
        ("Toplam {total}", "Toplam 9", true),
        ("Sabit üst bilgi", "Sabit üst bilgi", false),
    ] {
        let header = pdf_core::HeaderFooter {
            cells: [
                text.into(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
            ],
            style,
            date: "2026-12-01".into(),
            scope: Scope::All,
            keep: Keep::Removable,
        };
        info.header_footer = Some(header.clone());
        worker.set_page_info(info.clone()).unwrap();
        let split = worker.split(vec![vec![2]], dir.path().to_owned(), "split".into());
        assert!(split.failed.is_none(), "{:?}", split.failed);
        let (extracted, _) = worker
            .extract(
                vec![pdf_core::PageRef {
                    source: 0,
                    page: 2,
                    rotation: 0,
                }],
                dir.path().to_owned(),
                "extract".into(),
            )
            .unwrap();
        let mut expected = watermark();
        expected.header_footer = (!has_counter).then_some(header);
        for path in [&split.written[0], &extracted] {
            assert!(page_text(path).contains(visible));
            assert_eq!(open(path).page_info().unwrap(), expected);
        }
    }
}

#[test]
fn merge_keeps_visible_page_info_drops_settings() {
    let dir = TestDir::new();
    let source = dir.path().join("source.pdf");
    let output = dir.path().join("merged.pdf");
    let raster = |pdf: &PdfDocument, index| {
        pdf.load_page(index)
            .unwrap()
            .to_pixmap(
                &mupdf::Matrix::IDENTITY,
                &mupdf::Colorspace::device_rgb(),
                false,
                true,
            )
            .unwrap()
            .samples()
            .to_vec()
    };
    let mut inputs = Vec::new();
    let mut expected = Vec::new();
    for (name, label) in [
        ("first.pdf", "First watermark"),
        ("second.pdf", "Second watermark"),
    ] {
        let path = dir.path().join(name);
        document(&source, 1);
        let worker = open(&source);
        let mut info = watermark();
        if let WatermarkContent::Text { text, .. } = &mut info.watermark.as_mut().unwrap().content {
            *text = label.into();
        }
        worker.set_page_info(info).unwrap();
        save_as(&worker, &path);
        assert!(page_text(&path).contains(label));
        let mut saved = PdfDocument::open(path.to_str().unwrap()).unwrap();
        expected.push(raster(&saved, 0));
        if inputs.is_empty() {
            let wrapper = saved
                .find_page(0)
                .unwrap()
                .get_dict("Contents")
                .unwrap()
                .unwrap()
                .get_array(0)
                .unwrap()
                .unwrap();
            assert!(wrapper.get_dict("YadatasPageInfoWrap").unwrap().is_some());
            let mut page = saved.new_page((400., 400.)).unwrap().object();
            page.dict_put("Contents", wrapper).unwrap();
            expected.push(raster(&saved, 1));
            let shared = dir.path().join("shared-wrapper.pdf");
            saved.save(shared.to_str().unwrap()).unwrap();
            inputs.push(shared);
            continue;
        }
        inputs.push(path);
    }
    let worker = open(&inputs[0]);
    let second = worker.add_source(inputs[1].clone(), None).unwrap();
    worker
        .merge(vec![0, second.source], output.clone())
        .unwrap();
    let merged = open(&output);
    assert_eq!(merged.page_info().unwrap(), PageInfo::default());
    let pdf = PdfDocument::open(output.to_str().unwrap()).unwrap();
    assert!(pdf.optional_content_groups().unwrap().is_empty());
    for (index, pixels) in expected.iter().enumerate() {
        assert!(raster(&pdf, index as i32) == *pixels, "page {index}");
        assert!(!contents(&pdf, index as i32)
            .windows(3)
            .any(|op| op == b"BDC"));
    }
    for xref in 1..pdf.count_objects().unwrap() as i32 {
        if let Some(object) = pdf.xref_object(xref).unwrap() {
            assert!(object.get_dict("YadatasPageInfo").unwrap().is_none());
            assert!(object.get_dict("YadatasPageInfoWrap").unwrap().is_none());
            if let Some(name) = object.get_dict("Name").unwrap() {
                assert_ne!(name.as_string().ok().as_deref(), Some("Yadataş filigranı"));
            }
        }
    }
}

#[test]
fn garbled_settings_ignored_content_kept() {
    let dir = TestDir::new();
    let source = dir.path().join("source.pdf");
    let output = dir.path().join("output.pdf");
    let mut pdf = PdfDocument::new();
    let mut page = pdf.new_page((400., 400.)).unwrap();
    let ocg = pdf.add_optional_content_group("Yadataş filigranı").unwrap();
    pdf.new_indirect(ocg.xref(), 0)
        .unwrap()
        .dict_put("YadatasPageInfo", PdfObject::new_string("{").unwrap())
        .unwrap();
    let layer = page.register_optional_content_ref(&mut pdf, ocg).unwrap();
    page.insert_contents(
        &mut pdf,
        format!("/OC {layer} BDC q 1 0 0 rg 100 100 80 80 re f Q EMC").as_bytes(),
        true,
    )
    .unwrap();
    pdf.save(source.to_str().unwrap()).unwrap();
    let worker = open(&source);
    assert_eq!(worker.page_info().unwrap(), PageInfo::default());
    let before = worker.render_screen(0, 1., 0).unwrap().rgba;
    save_as(&worker, &output);
    assert_eq!(block_count(&output), 1);
    assert!(before == open(&output).render_screen(0, 1., 0).unwrap().rgba);
}

#[test]
fn resave_does_not_duplicate_watermark() {
    let dir = TestDir::new();
    let source = dir.path().join("source.pdf");
    let output = dir.path().join("output.pdf");
    document(&source, 1);
    let worker = DocWorker::spawn(source, None).unwrap();
    worker.set_page_info(watermark()).unwrap();
    worker.save(SaveTarget::As(output.clone())).unwrap();
    drop(worker);
    let worker = DocWorker::spawn(output.clone(), None).unwrap();
    worker.save(SaveTarget::Overwrite).unwrap();
    assert_eq!(block_count(&output), 1);
}

#[test]
fn resave_keeps_front_watermark_graphics_depth_constant() {
    let dir = TestDir::new();
    let source = dir.path().join("source.pdf");
    let output = dir.path().join("output.pdf");
    let mut pdf = PdfDocument::new();
    let mut page = pdf.new_page((400., 400.)).unwrap();
    page.insert_contents(
        &mut pdf,
        b"2 0 0 2 10 10 cm q 0 0 1 rg 20 20 30 30 re f Q\n",
        true,
    )
    .unwrap();
    pdf.save(source.to_str().unwrap()).unwrap();
    drop(pdf);
    let worker = open(&source);
    worker.set_page_info(watermark()).unwrap();
    let pending = worker.render_screen(0, 1., 0).unwrap().rgba;
    save_as(&worker, &output);
    let depth = || {
        let pdf = PdfDocument::open(output.to_str().unwrap()).unwrap();
        let mut depth = 0;
        let mut max = 0;
        let stream = contents(&pdf, 0);
        for op in stream.split(|b| b.is_ascii_whitespace()) {
            match op {
                b"q" => {
                    depth += 1;
                    max = max.max(depth);
                }
                b"Q" => depth -= 1,
                _ => {}
            }
        }
        assert_eq!(depth, 0, "{}", String::from_utf8_lossy(&stream));
        max
    };
    let first = depth();
    for _ in 0..2 {
        worker.save(SaveTarget::Overwrite).unwrap();
        assert_eq!(depth(), first);
        assert!(worker.render_screen(0, 1., 0).unwrap().rgba == pending);
    }
}

#[test]
fn turkish_watermark_roundtrips_through_pdf() {
    let dir = TestDir::new();
    let source = dir.path().join("source.pdf");
    let output = dir.path().join("output.pdf");
    let legacy = dir.path().join("legacy.pdf");
    document(&source, 1);
    let worker = open(&source);
    let mut info = watermark();
    let label = "İğdır Şube — ğüşöçı";
    if let WatermarkContent::Text { text, .. } = &mut info.watermark.as_mut().unwrap().content {
        *text = label.into();
    }
    worker.set_page_info(info.clone()).unwrap();
    save_as(&worker, &output);
    assert!(page_text(&output).contains(label));
    assert_eq!(open(&output).page_info().unwrap(), info);
    let pdf = PdfDocument::open(output.to_str().unwrap()).unwrap();
    let groups = pdf.optional_content_groups().unwrap();
    assert_eq!(groups[0].name.as_deref(), Some("Yadataş filigranı"));
    let mut group = pdf.new_indirect(groups[0].reference.xref(), 0).unwrap();
    let name = group.get_dict("Name").unwrap().unwrap().as_bytes().unwrap();
    let expected: Vec<_> = [0xfe, 0xff]
        .into_iter()
        .chain(
            "Yadataş filigranı"
                .encode_utf16()
                .flat_map(u16::to_be_bytes),
        )
        .collect();
    assert_eq!(name, expected);
    let raw_utf8 = pdf
        .new_object_from_str("<596164617461c59f2066696c696772616ec4b1>")
        .unwrap();
    group.dict_put("Name", raw_utf8).unwrap();
    pdf.save(legacy.to_str().unwrap()).unwrap();
    assert_eq!(open(&legacy).page_info().unwrap(), info);
}

#[test]
fn page_info_layer_is_identified_by_settings() {
    let dir = TestDir::new();
    let source = dir.path().join("source.pdf");
    let output = dir.path().join("output.pdf");
    let renamed = dir.path().join("renamed.pdf");
    document(&source, 1);
    let worker = open(&source);
    worker.set_page_info(watermark()).unwrap();
    save_as(&worker, &output);
    let mut pdf = PdfDocument::open(output.to_str().unwrap()).unwrap();
    let groups = pdf.optional_content_groups().unwrap();
    pdf.new_indirect(groups[0].reference.xref(), 0)
        .unwrap()
        .dict_put("Name", PdfObject::new_string("Renamed").unwrap())
        .unwrap();
    pdf.add_optional_content_group("Yadataş filigranı").unwrap();
    pdf.save(renamed.to_str().unwrap()).unwrap();
    let worker = open(&renamed);
    assert_eq!(worker.page_info().unwrap(), watermark());
    worker.save(SaveTarget::Overwrite).unwrap();
    let pdf = PdfDocument::open(renamed.to_str().unwrap()).unwrap();
    assert_eq!(pdf.optional_content_groups().unwrap().len(), 2);
    assert_eq!(block_count(&renamed), 1);
}

#[test]
fn foreign_watermark_removal_keeps_2a_mark() {
    let dir = TestDir::new();
    let source = dir.path().join("source.pdf");
    let output = dir.path().join("output.pdf");
    let mut pdf = PdfDocument::new();
    let page = pdf.new_page((400., 400.)).unwrap();
    let annot = pdf
        .new_object_from_str("<< /Type /Annot /Subtype /Watermark /Rect [10 10 100 60] >>")
        .unwrap();
    let mut annots = pdf.new_array().unwrap();
    annots.array_push(pdf.add_object(&annot).unwrap()).unwrap();
    page.object().dict_put("Annots", annots).unwrap();
    pdf.save(source.to_str().unwrap()).unwrap();
    drop(pdf);
    let worker = open(&source);
    worker
        .apply_mark(
            0,
            MarkOp::Add(Mark::Note {
                at: PointPt { x: 28., y: 40. },
                text: "Denetim notu".into(),
                created: "2026-12-01T12:00:00Z".into(),
            }),
        )
        .unwrap();
    save_as(&worker, &output);
    worker.set_page_info(foreign()).unwrap();
    worker.save(SaveTarget::Overwrite).unwrap();
    let reopened = open(&output);
    let marks = reopened.marks(0).unwrap().marks;
    assert_eq!(marks.len(), 1);
    assert!(matches!(&marks[0].mark, Mark::Note { text, .. } if text == "Denetim notu"));
    let pdf = PdfDocument::open(output.to_str().unwrap()).unwrap();
    let annots = pdf
        .find_page(0)
        .unwrap()
        .get_dict("Annots")
        .unwrap()
        .unwrap();
    assert_eq!(annots.len().unwrap(), 1);
    assert_eq!(
        annots
            .get_array(0)
            .unwrap()
            .unwrap()
            .get_dict("Subtype")
            .unwrap()
            .unwrap()
            .as_name()
            .unwrap(),
        b"Text"
    );
}

#[test]
fn open_then_draw_not_doubled() {
    let dir = TestDir::new();
    let source = dir.path().join("source.pdf");
    let output = dir.path().join("output.pdf");
    document(&source, 1);
    let worker = DocWorker::spawn(source, None).unwrap();
    let blank = worker.render_screen(0, 1., 0).unwrap().rgba;
    worker.set_page_info(watermark()).unwrap();
    let pending = worker.render_screen(0, 1., 0).unwrap().rgba;
    assert_ne!(pending, blank);
    worker.save(SaveTarget::As(output.clone())).unwrap();
    drop(worker);
    let worker = DocWorker::spawn(output, None).unwrap();
    let reopened = worker.render_screen(0, 1., 0).unwrap().rgba;
    assert!(
        reopened == pending,
        "reopened watermark differs from the pending watermark"
    );
    worker.set_page_info(PageInfo::default()).unwrap();
    assert!(worker.render_screen(0, 1., 0).unwrap().rgba == blank);
}

fn encrypted_fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/forms_encrypted.pdf")
}

fn change_password() -> SaveOptions {
    SaveOptions {
        compress: Some(CompressLevel::Balanced),
        security: Some(Security::Set {
            user_password: "yeni şifre".into(),
            allow_print: true,
            allow_copy: false,
            allow_modify: true,
        }),
    }
}

#[test]
fn encrypted_doc_keeps_page_info() {
    let dir = TestDir::new();
    let output = dir.path().join("output.pdf");
    let worker = DocWorker::spawn(encrypted_fixture(), Some("test123".into())).unwrap();
    worker.set_page_info(watermark()).unwrap();
    save_as(&worker, &output);
    assert!(DocWorker::spawn(output.clone(), None).is_err());
    assert_eq!(
        DocWorker::spawn(output.clone(), Some("test123".into()))
            .unwrap()
            .page_info()
            .unwrap(),
        watermark()
    );
    worker
        .save_with_options(SaveTarget::Overwrite, false, change_password())
        .unwrap();
    assert!(DocWorker::spawn(output.clone(), Some("test123".into())).is_err());
    assert_eq!(
        DocWorker::spawn(output, Some("yeni şifre".into()))
            .unwrap()
            .page_info()
            .unwrap(),
        watermark()
    );
}

#[test]
fn encrypted_balanced_image_watermark_survives_password_change() {
    let dir = TestDir::new();
    let output = dir.path().join("output.pdf");
    let worker = DocWorker::spawn(encrypted_fixture(), Some("test123".into())).unwrap();
    let (image, _) = worker.add_image(noisy_watermark_png()).unwrap();
    let mut info = watermark();
    info.watermark.as_mut().unwrap().content = WatermarkContent::Image {
        image,
        scale: 0.05,
        opacity: 0.6,
    };
    worker.set_page_info(info).unwrap();
    let saved = worker
        .save_with_options(SaveTarget::As(output.clone()), false, change_password())
        .unwrap();
    assert!(!saved
        .warnings
        .contains(&pdf_core::WriteWarning::CompressionNoGain));
    assert!(DocWorker::spawn(output.clone(), Some("test123".into())).is_err());
    let reopened = DocWorker::spawn(output.clone(), Some("yeni şifre".into())).unwrap();
    assert!(matches!(
        reopened.page_info().unwrap().watermark.unwrap().content,
        WatermarkContent::Image {
            scale: 0.05,
            opacity: 0.6,
            ..
        }
    ));
    let mut pdf = PdfDocument::open(output.to_str().unwrap()).unwrap();
    assert!(pdf.authenticate("yeni şifre").unwrap());
    let group = pdf
        .new_indirect(
            pdf.optional_content_groups().unwrap()[0].reference.xref(),
            0,
        )
        .unwrap();
    let image = group.get_dict("YadatasPageInfoImage").unwrap().unwrap();
    assert!(image.get_dict("Width").unwrap().unwrap().as_int().unwrap() < 500);
}

#[test]
fn remove_all_purges_ocg_and_settings() {
    let dir = TestDir::new();
    let source = dir.path().join("source.pdf");
    let output = dir.path().join("output.pdf");
    document(&source, 1);
    let worker = open(&source);
    worker.set_page_info(watermark()).unwrap();
    save_as(&worker, &output);
    worker.set_page_info(PageInfo::default()).unwrap();
    worker.save(SaveTarget::Overwrite).unwrap();
    let pdf = PdfDocument::open(output.to_str().unwrap()).unwrap();
    assert!(pdf
        .catalog()
        .unwrap()
        .get_dict("OCProperties")
        .unwrap()
        .is_none());
    assert!(pdf
        .find_page(0)
        .unwrap()
        .get_dict("Resources")
        .unwrap()
        .unwrap()
        .get_dict("Properties")
        .unwrap()
        .is_none());
    let needle = b"Yadatas Test Watermark";
    let has = |bytes: &[u8]| bytes.windows(needle.len()).any(|window| window == needle);
    assert!(!has(&std::fs::read(&output).unwrap()));
    for xref in 1..pdf.xref_len().unwrap() as i32 {
        let object = pdf.new_indirect(xref, 0).unwrap();
        if object.is_stream().unwrap() {
            assert!(!has(&object.read_stream().unwrap()));
        }
        assert!(object.get_dict("YadatasPageInfo").unwrap().is_none());
    }
    assert!(page_text(&output).is_empty());
}

#[test]
fn upright_jpeg_watermark_keeps_original_dct_stream() {
    let jpeg = watermark_jpeg(2049, 32);
    with_saved_jpeg_watermark(jpeg.clone(), |image| {
        assert_eq!(
            image.get_dict("Filter").unwrap().unwrap().as_name().unwrap(),
            b"DCTDecode"
        );
        assert_eq!(image.read_raw_stream().unwrap(), jpeg);
    });
}

#[test]
fn rotated_jpeg_watermark_is_saved_upright() {
    let jpeg = watermark_jpeg(16, 8);
    let exif = b"\xff\xe1\x00\x22Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
    let rotated = [&jpeg[..2], exif.as_slice(), &jpeg[2..]].concat();
    with_saved_jpeg_watermark(rotated, |image| {
        for (key, expected) in [("Width", 8), ("Height", 16)] {
            assert_eq!(image.get_dict(key).unwrap().unwrap().as_int().unwrap(), expected);
        }
        assert_ne!(
            image.get_dict("Filter").unwrap().unwrap().as_name().unwrap(),
            b"DCTDecode"
        );
    });
}

fn watermark_jpeg(width: i32, height: i32) -> Vec<u8> {
    let mut pixmap = mupdf::Pixmap::new_with_w_h(&mupdf::Colorspace::device_rgb(), width, height, false).unwrap();
    pixmap.clear_with(123).unwrap();
    let mut jpeg = Vec::new();
    pixmap.write_jpeg(&mut jpeg, 90).unwrap();
    jpeg
}

fn with_saved_jpeg_watermark(bytes: Vec<u8>, check: impl FnOnce(PdfObject)) {
    let dir = TestDir::new();
    let source = dir.path().join("source.pdf");
    let output = dir.path().join("output.pdf");
    document(&source, 1);
    let worker = open(&source);
    let (image, _) = worker.add_image(bytes).unwrap();
    let mut info = watermark();
    info.watermark.as_mut().unwrap().content = WatermarkContent::Image {
        image,
        scale: 1.,
        opacity: 0.5,
    };
    worker.set_page_info(info).unwrap();
    worker.render_screen(0, 1., u64::MAX).unwrap();
    save_as(&worker, &output);

    let pdf = PdfDocument::open(output.to_str().unwrap()).unwrap();
    let group = pdf.optional_content_groups().unwrap()[0].reference;
    let object = pdf.new_indirect(group.xref(), 0).unwrap();
    check(object.get_dict("YadatasPageInfoImage").unwrap().unwrap());
}

#[test]
fn image_watermark_survives_reopen_and_prune() {
    let dir = TestDir::new();
    let source = dir.path().join("source.pdf");
    let output = dir.path().join("output.pdf");
    document(&source, 2);
    let worker = open(&source);
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
        12,
        24,
        image::Rgba([225, 0, 20, 125]),
    ))
    .write_to(&mut png, image::ImageFormat::Png)
    .unwrap();
    let bytes = png.into_inner();
    let (id, _) = worker.add_image(bytes.clone()).unwrap();
    let mut info = watermark();
    info.watermark.as_mut().unwrap().content = WatermarkContent::Image {
        image: id,
        scale: 1.5,
        opacity: 0.5,
    };
    let blank = worker.render_screen(0, 1., 0).unwrap().rgba;
    worker.set_page_info(info).unwrap();
    let pending = worker.render_screen(0, 1., 0).unwrap().rgba;
    save_as(&worker, &output);
    drop(worker);
    let worker = open(&output);
    let applied = worker.page_info().unwrap();
    assert!(matches!(
        applied.watermark.as_ref().unwrap().content,
        WatermarkContent::Image { .. }
    ));
    let pdf = PdfDocument::open(output.to_str().unwrap()).unwrap();
    let groups = pdf.optional_content_groups().unwrap();
    assert_eq!(groups.len(), 1);
    let group = pdf.new_indirect(groups[0].reference.xref(), 0).unwrap();
    let object = group
        .get_dict("YadatasPageInfoImage")
        .unwrap()
        .unwrap()
        .as_indirect()
        .unwrap();
    let json = group
        .get_dict("YadatasPageInfo")
        .unwrap()
        .unwrap()
        .as_string()
        .unwrap();
    assert!(json.contains(&format!(r#""kind":"image","image":{object},"#)));
    let images = (1..pdf.xref_len().unwrap() as i32)
        .filter(|&xref| {
            pdf.new_indirect(xref, 0)
                .unwrap()
                .get_dict("Subtype")
                .unwrap()
                .is_some_and(|subtype| subtype.as_name().unwrap() == b"Image")
        })
        .collect::<Vec<_>>();
    assert!(images.contains(&object));
    assert_eq!(
        images.len(),
        2,
        "görsel ve saydamlık maskesi birer kez yazılır"
    );
    let drawn = worker.render_screen(0, 1., 0).unwrap().rgba;
    assert!(drawn != blank);
    let external = pdf_core::Document::open(&output, None)
        .unwrap()
        .render_page(0, 1.)
        .unwrap()
        .rgba;
    let middle = (200 * 400 + 200) * 4;
    for i in middle..middle + 3 {
        assert!(drawn[i].abs_diff(pending[i]) <= 2);
        assert!(external[i].abs_diff(pending[i]) <= 2);
    }
    worker.set_page_info(PageInfo::default()).unwrap();
    worker.add_image(bytes).unwrap();
    worker.undo().unwrap();
    assert_eq!(worker.page_info().unwrap(), applied);
    assert!(worker.render_screen(0, 1., 0).unwrap().rgba == drawn);
}

#[test]
fn full_combo_save() {
    let dir = TestDir::new();
    let input = dir.path().join("input.pdf");
    let output = dir.path().join("output.pdf");
    let mut pdf = PdfDocument::open(encrypted_fixture().to_str().unwrap()).unwrap();
    assert!(pdf.authenticate("test123").unwrap());
    pdf.set_outlines(&[mupdf::Outline {
        title: "Denetim yer imi".into(),
        uri: Some("#page=1".into()),
        dest: None,
        down: vec![],
    }])
    .unwrap();
    use mupdf::pdf::PdfWriteOptions;
    let mut options = PdfWriteOptions::default();
    options.set_encryption(mupdf::pdf::document::Encryption::Keep);
    pdf.save_with_options(input.to_str().unwrap(), options)
        .unwrap();
    let worker = DocWorker::spawn(input, Some("test123".into())).unwrap();
    let field = worker
        .fields(0)
        .unwrap()
        .fields
        .into_iter()
        .find(|field| field.name == "adsoyad")
        .unwrap();
    let value = FieldValue::Text("Görünür alan".into());
    worker.set_field(0, field.obj, value.clone()).unwrap();
    worker
        .apply_mark(
            0,
            MarkOp::Add(Mark::Note {
                at: PointPt { x: 28., y: 40. },
                text: "Denetim notu".into(),
                created: "2026-12-01T12:00:00Z".into(),
            }),
        )
        .unwrap();
    worker.set_page_info(watermark()).unwrap();
    worker
        .save_with_options(SaveTarget::As(output.clone()), false, change_password())
        .unwrap();
    let reopened = DocWorker::spawn(output.clone(), Some("yeni şifre".into())).unwrap();
    assert_eq!(reopened.page_info().unwrap(), watermark());
    assert!(reopened
        .fields(0)
        .unwrap()
        .fields
        .iter()
        .any(|field| field.name == "adsoyad" && field.value == value));
    assert!(reopened
        .marks(0)
        .unwrap()
        .marks
        .iter()
        .any(|mark| matches!(&mark.mark, Mark::Note { text, .. } if text == "Denetim notu")));
    let mut pdf = PdfDocument::open(output.to_str().unwrap()).unwrap();
    assert!(pdf.authenticate("yeni şifre").unwrap());
    assert_eq!(pdf.outlines().unwrap()[0].title, "Denetim yer imi");
}

#[test]
fn foreign_unbalanced_block_is_preserved() {
    let dir = TestDir::new();
    let source = dir.path().join("source.pdf");
    let output = dir.path().join("output.pdf");
    let mut pdf = PdfDocument::new();
    let mut bad = pdf.new_page((400., 400.)).unwrap();
    let mut good = pdf.new_page((400., 400.)).unwrap();
    let malformed =
        b"/Artifact << /Subtype /Watermark >> BDC /Span BMC q 1 0 0 rg 50 100 40 80 re f Q EMC\n";
    bad.insert_contents(&mut pdf, malformed, true).unwrap();
    good.insert_contents(
        &mut pdf,
        b"/Artifact << /Subtype /Watermark >> BDC q 1 0 0 rg 50 100 40 80 re f Q EMC\n",
        true,
    )
    .unwrap();
    pdf.save(source.to_str().unwrap()).unwrap();
    let worker = open(&source);
    worker.set_page_info(foreign()).unwrap();
    save_as(&worker, &output);
    let pdf = PdfDocument::open(output.to_str().unwrap()).unwrap();
    assert!(contents(&pdf, 0)
        .windows(malformed.len())
        .any(|part| part == malformed));
    assert_eq!(
        contents(&pdf, 1)
            .split(|b| b.is_ascii_whitespace())
            .filter(|op| *op == b"BDC")
            .count(),
        0
    );
}

#[test]
fn foreign_removal_leaves_damaged_stream_and_annotation_untouched() {
    let dir = TestDir::new();
    let source = dir.path().join("source.pdf");
    let output = dir.path().join("output.pdf");
    let mut pdf = PdfDocument::new();
    let mut bad = pdf.new_page((400., 400.)).unwrap();
    let mut good = pdf.new_page((400., 400.)).unwrap();
    let artifact = b"/Artifact << /Subtype /Watermark >> BDC q 1 0 0 rg 50 100 40 80 re f Q EMC\n";
    bad.insert_contents(&mut pdf, artifact, true).unwrap();
    good.insert_contents(&mut pdf, artifact, true).unwrap();
    let dict = pdf
        .new_object_from_str("<< /Filter /FlateDecode >>")
        .unwrap();
    let damaged = pdf
        .add_stream(
            &mupdf::Buffer::from_bytes(b"bad zlib data").unwrap(),
            Some(&dict),
            true,
        )
        .unwrap();
    let mut bad_contents = bad.object().get_dict("Contents").unwrap().unwrap();
    bad_contents.array_push(damaged).unwrap();
    let mut annots = pdf.new_array().unwrap();
    let annot = pdf
        .new_object_from_str("<< /Type /Annot /Subtype /Watermark /Rect [10 10 100 60] >>")
        .unwrap();
    annots.array_push(pdf.add_object(&annot).unwrap()).unwrap();
    bad.object().dict_put("Annots", annots).unwrap();
    pdf.save(source.to_str().unwrap()).unwrap();
    let worker = open(&source);
    worker.set_page_info(foreign()).unwrap();
    save_as(&worker, &output);
    let pdf = PdfDocument::open(output.to_str().unwrap()).unwrap();
    let page = pdf.find_page(0).unwrap();
    let streams = page.get_dict("Contents").unwrap().unwrap();
    assert_eq!(streams.len().unwrap(), 2);
    assert_eq!(
        streams
            .get_array(0)
            .unwrap()
            .unwrap()
            .read_stream()
            .unwrap(),
        artifact
    );
    assert_eq!(page.get_dict("Annots").unwrap().unwrap().len().unwrap(), 1);
    assert!(!String::from_utf8_lossy(&contents(&pdf, 1)).contains("/Artifact"));
}

fn add_damaged_content(pdf: &mut PdfDocument, page: i32, corrupt_flate: bool) {
    let part = if corrupt_flate {
        let dict = pdf
            .new_object_from_str("<< /Filter /FlateDecode >>")
            .unwrap();
        pdf.add_stream(
            &mupdf::Buffer::from_bytes(b"bad zlib data").unwrap(),
            Some(&dict),
            true,
        )
        .unwrap()
    } else {
        let xref = pdf.add_object(&PdfObject::new_int(0).unwrap()).unwrap();
        let number = xref.as_indirect().unwrap();
        pdf.delete_object(number).unwrap();
        xref
    };
    pdf.find_page(page)
        .unwrap()
        .get_dict("Contents")
        .unwrap()
        .unwrap()
        .array_push(part)
        .unwrap();
}

fn save_with_damaged_other_page(corrupt_flate: bool) {
    let dir = TestDir::new();
    let source = dir.path().join("source.pdf");
    let output = dir.path().join("output.pdf");
    let mut pdf = PdfDocument::new();
    pdf.new_page((400., 400.)).unwrap();
    pdf.new_page((400., 400.))
        .unwrap()
        .insert_contents(&mut pdf, b"0 0 1 rg 25 25 30 30 re f\n", true)
        .unwrap();
    add_damaged_content(&mut pdf, 1, corrupt_flate);
    pdf.save(source.to_str().unwrap()).unwrap();
    drop(pdf);

    let worker = open(&source);
    let original = worker.render_screen(1, 1., 0).unwrap().rgba;
    let mut info = watermark();
    info.watermark.as_mut().unwrap().scope = Scope::Pages(vec![worker.info().page_uids[0]]);
    worker.set_page_info(info).unwrap();
    let pending = worker.render_screen(0, 1., 0).unwrap().rgba;
    save_as(&worker, &output);
    drop(worker);

    let worker = open(&output);
    let mut expected = watermark();
    expected.watermark.as_mut().unwrap().scope = Scope::Pages(vec![worker.info().page_uids[0]]);
    assert_eq!(worker.page_info().unwrap(), expected);
    assert!(worker.render_screen(0, 1., 0).unwrap().rgba == pending);
    assert!(worker.render_screen(1, 1., 0).unwrap().rgba == original);
}

#[test]
fn damaged_other_page_does_not_block_save() {
    save_with_damaged_other_page(false);
}

#[test]
fn damaged_other_page_does_not_block_save_with_corrupt_flate() {
    save_with_damaged_other_page(true);
}

#[test]
fn damaged_watermarked_page_refuses_rewrite() {
    let dir = TestDir::new();
    let source = dir.path().join("source.pdf");
    let saved = dir.path().join("saved.pdf");
    document(&source, 1);
    let worker = open(&source);
    worker.set_page_info(watermark()).unwrap();
    save_as(&worker, &saved);
    drop(worker);

    for (name, corrupt_flate) in [("missing.pdf", false), ("flate.pdf", true)] {
        let damaged = dir.path().join(name);
        let mut pdf = PdfDocument::open(saved.to_str().unwrap()).unwrap();
        add_damaged_content(&mut pdf, 0, corrupt_flate);
        pdf.save(damaged.to_str().unwrap()).unwrap();
        drop(pdf);

        let original = std::fs::read(&damaged).unwrap();
        let worker = open(&damaged);
        assert_eq!(worker.page_info().unwrap(), watermark());
        let expected = CoreError::Internal("pdf operation failed".into());
        assert_eq!(worker.save(SaveTarget::Overwrite).unwrap_err(), expected);
        assert_eq!(std::fs::read(&damaged).unwrap(), original);
        let other = worker.add_source(source.clone(), None).unwrap();
        let merged = dir.path().join("merged.pdf");
        assert_eq!(
            worker
                .merge(vec![0, other.source], merged.clone())
                .unwrap_err(),
            expected
        );
        assert!(!merged.exists());
        assert_eq!(std::fs::read(&damaged).unwrap(), original);
        worker.set_page_info(PageInfo::default()).unwrap();
        assert_eq!(worker.save(SaveTarget::Overwrite).unwrap_err(), expected);
        assert_eq!(std::fs::read(&damaged).unwrap(), original);
    }
}

#[test]
fn page_info_writes_output_indexes_and_one_block_per_placement() {
    let dir = TestDir::new();
    let source = dir.path().join("source.pdf");
    let output = dir.path().join("output.pdf");
    document(&source, 3);
    let worker = open(&source);
    let uids = worker.info().page_uids;
    let style = TextStyle {
        font: FontName::Arial,
        size_pt: 12.,
        color: [0, 0, 0],
    };
    let mut info = watermark();
    let watermark = info.watermark.as_mut().unwrap();
    watermark.placement = Placement::Back;
    watermark.scope = Scope::Pages(vec![uids[2]]);
    info.numbers = Some(pdf_core::PageNumbers {
        format: pdf_core::NumberFormat::Plain,
        slot: pdf_core::Slot::BottomRight,
        start: 1,
        style,
        scope: Scope::All,
        keep: Keep::Removable,
    });
    worker.set_page_info(info).unwrap();
    let order = [2, 0, 1];
    worker
        .apply_with_uids(
            order
                .iter()
                .map(|&page| pdf_core::PageRef {
                    source: 0,
                    page,
                    rotation: 0,
                })
                .collect(),
            order
                .iter()
                .map(|&page| Some(uids[page as usize]))
                .collect(),
        )
        .unwrap();
    save_as(&worker, &output);
    let pdf = PdfDocument::open(output.to_str().unwrap()).unwrap();
    let groups = pdf.optional_content_groups().unwrap();
    assert_eq!(groups.len(), 1);
    let group = pdf.new_indirect(groups[0].reference.xref(), 0).unwrap();
    let json = group
        .get_dict("YadatasPageInfo")
        .unwrap()
        .unwrap()
        .as_string()
        .unwrap();
    assert!(json.contains(r#""scope":{"kind":"pages","pages":[0]}"#));
    assert_eq!(block_count(&output), 2);
    let worker = open(&output);
    assert_eq!(
        worker.page_info().unwrap().watermark.unwrap().scope,
        Scope::Pages(vec![worker.info().page_uids[0]])
    );
}

#[test]
fn scoped_watermark_keeps_shared_resources_clean() {
    let dir = TestDir::new();
    let source = dir.path().join("source.pdf");
    let output = dir.path().join("output.pdf");
    let mut pdf = PdfDocument::new();
    let first = pdf.new_page((400., 400.)).unwrap();
    let second = pdf.new_page((400., 400.)).unwrap();
    let shared = pdf.add_object(&pdf.new_dict().unwrap()).unwrap();
    first
        .object()
        .dict_put("Resources", shared.clone())
        .unwrap();
    second.object().dict_put("Resources", shared).unwrap();
    pdf.save(source.to_str().unwrap()).unwrap();
    let worker = open(&source);
    let mut info = watermark();
    info.watermark.as_mut().unwrap().scope = Scope::Pages(vec![worker.info().page_uids[0]]);
    worker.set_page_info(info).unwrap();
    save_as(&worker, &output);
    let pdf = PdfDocument::open(output.to_str().unwrap()).unwrap();
    let properties = |page| {
        pdf.find_page(page)
            .unwrap()
            .get_dict_inheritable("Resources")
            .unwrap()
            .unwrap()
            .get_dict("Properties")
            .unwrap()
    };
    assert!(properties(0).is_some());
    assert!(properties(1).is_none());
}

#[test]
fn redaction_verifies_with_watermark_over_the_erased_area() {
    let dir = TestDir::new();
    let source = dir.path().join("source.pdf");
    let output = dir.path().join("output.pdf");
    let mut pdf = PdfDocument::new();
    let mut page = pdf.new_page((400., 400.)).unwrap();
    let resources = pdf
        .new_object_from_str(
            "<< /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >>",
        )
        .unwrap();
    page.object().dict_put("Resources", resources).unwrap();
    page.insert_contents(
        &mut pdf,
        b"q BT /F1 24 Tf 110 200 Td (GIZLI-SIL) Tj ET Q\n",
        true,
    )
    .unwrap();
    pdf.save(source.to_str().unwrap()).unwrap();
    let worker = open(&source);
    worker
        .apply_draft(pdf_core::DraftOp::Add(vec![(
            0,
            pdf_core::RectPt {
                x: 105.,
                y: 170.,
                w: 170.,
                h: 60.,
            },
            pdf_core::Fill::White,
        )]))
        .unwrap();
    worker.erase().unwrap();
    worker.set_page_info(watermark()).unwrap();
    let saved = worker
        .save_with_options(
            SaveTarget::As(output.clone()),
            false,
            SaveOptions {
                compress: Some(CompressLevel::Light),
                security: None,
            },
        )
        .unwrap();
    assert!(saved.redaction_verified);
    let text = page_text(&output);
    assert!(text.contains("Yadatas Test Watermark"));
    assert!(!text.contains("GIZLI-SIL"));
}

fn noisy_watermark_png() -> Vec<u8> {
    let mut png = std::io::Cursor::new(Vec::new());
    let mut state = 17u32;
    let image = image::RgbImage::from_fn(500, 500, |_, _| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let [r, g, b, _] = state.to_be_bytes();
        image::Rgb([r, g, b])
    });
    image::DynamicImage::ImageRgb8(image)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    png.into_inner()
}

#[test]
fn mismatched_watermark_image_size_is_ignored() {
    let dir = TestDir::new();
    let source = dir.path().join("source.pdf");
    let output = dir.path().join("output.pdf");
    let mismatch = dir.path().join("mismatch.pdf");
    document(&source, 1);
    let worker = open(&source);
    let (image, _) = worker.add_image(noisy_watermark_png()).unwrap();
    let mut info = watermark();
    info.watermark.as_mut().unwrap().content = WatermarkContent::Image {
        image,
        scale: 0.05,
        opacity: 1.,
    };
    worker.set_page_info(info).unwrap();
    save_as(&worker, &output);
    let pdf = PdfDocument::open(output.to_str().unwrap()).unwrap();
    let group = pdf.optional_content_groups().unwrap()[0].reference;
    pdf.new_indirect(group.xref(), 0)
        .unwrap()
        .dict_put(
            "YadatasPageInfoImageSize",
            pdf.new_object_from_str("[500 501]").unwrap(),
        )
        .unwrap();
    pdf.save(mismatch.to_str().unwrap()).unwrap();
    let reopened = open(&mismatch);
    assert_eq!(reopened.page_info().unwrap(), PageInfo::default());
    let rendered = reopened.render_screen(0, 1., 0).unwrap().rgba;
    assert!(
        rendered
            == pdf_core::Document::open(&mismatch, None)
                .unwrap()
                .render_page(0, 1.)
                .unwrap()
                .rgba
    );
}

#[test]
fn balanced_compression_keeps_one_watermark_image_and_its_extent() {
    let dir = TestDir::new();
    let source = dir.path().join("source.pdf");
    let output = dir.path().join("output.pdf");
    let damaged = dir.path().join("damaged.pdf");
    document(&source, 2);
    let worker = open(&source);
    let (image, _) = worker.add_image(noisy_watermark_png()).unwrap();
    let mut info = watermark();
    info.watermark.as_mut().unwrap().content = WatermarkContent::Image {
        image,
        scale: 0.05,
        opacity: 1.,
    };
    worker.set_page_info(info).unwrap();
    let saved = worker
        .save_with_options(
            SaveTarget::As(output.clone()),
            false,
            SaveOptions {
                compress: Some(CompressLevel::Balanced),
                security: None,
            },
        )
        .unwrap();
    assert!(!saved
        .warnings
        .contains(&pdf_core::WriteWarning::CompressionNoGain));
    let pdf = PdfDocument::open(output.to_str().unwrap()).unwrap();
    let mut group = pdf
        .new_indirect(
            pdf.optional_content_groups().unwrap()[0].reference.xref(),
            0,
        )
        .unwrap();
    let mut image = group.get_dict("YadatasPageInfoImage").unwrap().unwrap();
    assert!(image.get_dict("Width").unwrap().unwrap().as_int().unwrap() < 500);
    let images = (1..pdf.xref_len().unwrap() as i32)
        .filter(|&xref| {
            pdf.new_indirect(xref, 0)
                .unwrap()
                .get_dict("Subtype")
                .unwrap()
                .is_some_and(|value| value.as_name().unwrap() == b"Image")
        })
        .count();
    assert_eq!(images, 1);
    let reopened = open(&output);
    assert!(matches!(
        reopened.page_info().unwrap().watermark.unwrap().content,
        WatermarkContent::Image { scale: 0.05, .. }
    ));
    let pixels = reopened.render_screen(0, 1., 0).unwrap().rgba;
    let ink = pixels
        .chunks_exact(4)
        .filter(|pixel| pixel[0..3] != [255, 255, 255])
        .count();
    assert!((550..=700).contains(&ink), "{ink}");
    let width = image.get_dict("Width").unwrap().unwrap().as_int().unwrap();
    let height = image.get_dict("Height").unwrap().unwrap().as_int().unwrap();
    image
        .dict_put("Width", PdfObject::new_int(width + 1).unwrap())
        .unwrap();
    group
        .dict_put(
            "YadatasPageInfoImageSize",
            pdf.new_object_from_str(&format!("[{} {height}]", width + 1))
                .unwrap(),
        )
        .unwrap();
    pdf.save(damaged.to_str().unwrap()).unwrap();
    assert_eq!(open(&damaged).page_info().unwrap(), PageInfo::default());
}

/// Kaydedilen belgenin sayfasında filigran bölgesindeki (en az beyazdan ayrılan) pikselin RGB'si.
fn saved_watermark_pixel(bytes: Vec<u8>) -> Vec<[u8; 3]> {
    let dir = TestDir::new();
    let source = dir.path().join("source.pdf");
    let output = dir.path().join("output.pdf");
    document(&source, 1);
    let worker = open(&source);
    let (image, _) = worker.add_image(bytes).unwrap();
    let mut info = watermark();
    info.watermark.as_mut().unwrap().content = WatermarkContent::Image { image, scale: 1., opacity: 1. };
    worker.set_page_info(info).unwrap();
    save_as(&worker, &output);
    drop(worker);
    let mut pixels: Vec<[u8; 3]> = raster(&output)
        .chunks(4)
        .map(|p| [p[0], p[1], p[2]])
        .filter(|p| *p != [255, 255, 255])
        .collect();
    pixels.sort();
    pixels.dedup();
    pixels
}

#[test]
fn direct_watermark_images_keep_colour_and_transparency() {
    // CMYK (Adobe) JPEG: saf camgöbeği, kırmızı düşük.
    let hex = "ffd8ffee000e41646f626500640000000000ffdb0043000302020302020303030304030304050805050404050a070706080c0a0c0c0b0a0b0b0d0e12100d0e110e0b0b1016101113141515150c0f171816141812141514ffc000140800080010044311004d11005911004b1100ffc4001f0000010501010101010100000000000000000102030405060708090a0bffc400b5100002010303020403050504040000017d01020300041105122131410613516107227114328191a1082342b1c11552d1f02433627282090a161718191a25262728292a3435363738393a434445464748494a535455565758595a636465666768696a737475767778797a838485868788898a92939495969798999aa2a3a4a5a6a7a8a9aab2b3b4b5b6b7b8b9bac2c3c4c5c6c7c8c9cad2d3d4d5d6d7d8d9dae1e2e3e4e5e6e7e8e9eaf1f2f3f4f5f6f7f8f9faffda000e0443004d0059004b00003f00fcaaafd53afd53afd53a28a28affd9";
    let cmyk: Vec<u8> = (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect();
    let cyan = saved_watermark_pixel(cmyk);
    assert!(!cyan.is_empty() && cyan.iter().all(|p| p[0] < 80 && p[1] > 150 && p[2] > 200), "{cyan:?}");

    let png = |image: image::DynamicImage| {
        let mut out = std::io::Cursor::new(Vec::new());
        image.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    // Gri PNG: kanallar eşit kalır.
    let grey = saved_watermark_pixel(png(image::DynamicImage::ImageLuma8(image::GrayImage::from_pixel(8, 8, image::Luma([40])))));
    assert!(!grey.is_empty() && grey.iter().all(|p| p[0] == p[1] && p[1] == p[2] && p[0] < 80), "{grey:?}");
    // Yarı saydam PNG: sol yarı tamamen saydam (beyaz kalır), sağ yarı kırmızı.
    let rgba = image::RgbaImage::from_fn(8, 8, |x, _| if x < 4 { image::Rgba([0, 0, 255, 0]) } else { image::Rgba([255, 0, 0, 255]) });
    let red = saved_watermark_pixel(png(image::DynamicImage::ImageRgba8(rgba)));
    assert!(!red.is_empty() && red.iter().all(|p| p[0] > 200 && p[2] < 60), "{red:?}");
}
