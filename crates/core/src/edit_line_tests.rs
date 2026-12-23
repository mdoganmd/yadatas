use crate::workspace::{SaveTarget, Workspace, BACKUP_LIMIT_BYTES};
use crate::{
    CoreError, Document, DraftOp, EditRefusal, FieldValue, Fill, FontName, FontRefusal, LineEdit,
    LineInfo, LineStatus, Mark, MarkOp, RectPt, Rgb,
};
use mupdf::pdf::PdfDocument;
use mupdf::text_page::TextCharFlags;
use mupdf::{Buffer, TextPageFlags};
use std::path::PathBuf;
use std::sync::Arc;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn open(name: &str) -> Workspace {
    Workspace::open(fixture(name), None).unwrap()
}

fn basic(text: &str) -> LineInfo {
    open("edit_basic.pdf")
        .edit_lines(0)
        .unwrap()
        .lines
        .into_iter()
        .find(|line| line.text == text)
        .unwrap()
}

fn near(value: f32, expected: f32) {
    assert!((value - expected).abs() < 0.02, "{value} != {expected}");
}

fn inline_text_pdf(rotation: i32, family: &str, descriptor: bool) -> PdfDocument {
    let mut pdf = PdfDocument::new();
    let mut page = pdf.new_page((300., 200.)).unwrap().object();
    page.dict_put("Rotate", pdf.new_int(rotation).unwrap())
        .unwrap();

    let mut font = pdf.new_dict().unwrap();
    font.dict_put("Type", pdf.new_name("Font").unwrap())
        .unwrap();
    font.dict_put("Subtype", pdf.new_name("Type1").unwrap())
        .unwrap();
    font.dict_put("BaseFont", pdf.new_name(family).unwrap())
        .unwrap();
    if descriptor {
        let mut desc = pdf.new_dict().unwrap();
        desc.dict_put("Type", pdf.new_name("FontDescriptor").unwrap())
            .unwrap();
        desc.dict_put("FontName", pdf.new_name(family).unwrap())
            .unwrap();
        desc.dict_put("Flags", pdf.new_int(32).unwrap()).unwrap();
        font.dict_put("FontDescriptor", desc).unwrap();
    }
    let mut fonts = pdf.new_dict().unwrap();
    fonts.dict_put("F1", font).unwrap();
    let mut resources = pdf.new_dict().unwrap();
    resources.dict_put("Font", fonts).unwrap();
    page.dict_put("Resources", resources).unwrap();
    let stream = Buffer::from_bytes(b"BT /F1 12 Tf 60 80 Td (Ornek satir) Tj ET").unwrap();
    page.dict_put("Contents", pdf.add_stream(&stream, None, false).unwrap())
        .unwrap();
    pdf
}

fn inline_line(pdf: &PdfDocument) -> LineInfo {
    let doc = Document {
        inner: mupdf::Document::clone(pdf),
        pages: 1,
    };
    let mut result = doc.edit_lines(0, doc.page_size(0).unwrap(), 0).unwrap();
    assert_eq!(result.lines.len(), 1);
    result.lines.remove(0)
}

#[test]
fn lines_report_rect_baseline_size_color() {
    let line = basic("Renkli satir");
    near(line.rect.x, 72.);
    assert!(line.rect.y < 480. && line.rect.y + line.rect.h > 480.);
    assert!(line.rect.w > 60.);
    near(line.baseline, 480.);
    near(line.size, 14.);
    assert_eq!(line.color, Rgb(31, 89, 191));
}

#[test]
fn garamond_prefix_stripped() {
    assert_eq!(basic("Garamond satiri").font, "Garamond");
}

#[test]
fn base14_names_map_to_standard() {
    for (text, name) in [
        ("Helvetica satiri", FontName::Arial),
        ("Times satiri", FontName::TimesNewRoman),
        ("Courier satiri", FontName::CourierNew),
    ] {
        let line = basic(text);
        assert_eq!(line.nearest, name);
        assert_eq!(line.font_warning, None, "{}", line.font);
    }
    for (family, name) in [
        ("Helvetica-BoldOblique", FontName::Arial),
        ("Times-BoldItalic", FontName::TimesNewRoman),
        ("Courier-BoldOblique", FontName::CourierNew),
    ] {
        let line = inline_line(&inline_text_pdf(0, family, false));
        assert_eq!(line.nearest, name);
        assert_eq!(line.font_warning, None, "{family}");
    }
}

#[test]
fn missing_non_standard_font_still_warns() {
    let family = "YadatasMissingTestFamily";
    let line = inline_line(&inline_text_pdf(0, family, true));
    assert_eq!(line.font, family);
    assert_eq!(line.original, None);
    assert_eq!(line.font_warning, Some(FontRefusal::NotInstalled));
}

#[test]
fn bold_italic_detected() {
    let bold = basic("Kalin satir");
    let italic = basic("Italik satir");
    assert!(bold.bold && !bold.italic && !italic.bold && italic.italic);
}

#[test]
fn style_in_font_name_is_detected_without_flags() {
    // MuPDF, küçük harfli biçim eklerinden bayrak üretmez.
    let family = "YadatasTestFamily-bolditalic";
    let pdf = inline_text_pdf(0, family, true);
    let page = pdf.load_pdf_page(0).unwrap();
    let text = page
        .to_display_list(false)
        .unwrap()
        .to_text_page(TextPageFlags::COLLECT_STYLES)
        .unwrap();
    let block = text.blocks().next().unwrap();
    let row = block.lines().next().unwrap();
    let glyph = row.chars().next().unwrap();
    let font = glyph.font().unwrap();
    assert_eq!(font.name(), family);
    assert!(!font.is_bold() && !font.is_italic());
    assert!(!glyph.flags().contains(TextCharFlags::BOLD));

    let line = inline_line(&pdf);
    assert!(line.bold && line.italic);
}

#[test]
fn skewed_line_status() {
    assert_eq!(basic("Egik satir").status, LineStatus::Skewed);
    assert_eq!(basic("Times satiri").status, LineStatus::Editable);
}

#[test]
fn size_out_of_range_status() {
    let small = basic("Dipnot");
    near(small.size, 6.);
    assert_eq!(small.status, LineStatus::Editable);
    let large = basic("PDF");
    near(large.size, 160.);
    assert_eq!(large.status, LineStatus::SizeOutOfRange);
}

#[test]
fn unreadable_vs_real_question_mark() {
    let lines = open("edit_unreadable.pdf").edit_lines(0).unwrap().lines;
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].status, LineStatus::Unreadable);
    assert_eq!(lines[1].text, "Gercek soru?");
    assert_eq!(lines[1].status, LineStatus::Editable);
}

#[test]
fn rtl_is_complex_script() {
    let lines = open("edit_rtl.pdf").edit_lines(0).unwrap().lines;
    assert!(!lines.is_empty());
    assert!(lines
        .iter()
        .all(|line| line.status == LineStatus::ComplexScript));
}

#[test]
fn ocr_only_page_is_scanned() {
    let worker = crate::DocWorker::spawn(fixture("edit_ocr.pdf"), None).unwrap();
    let result = worker.edit_lines(0).unwrap();
    assert!(result.scanned && result.lines.is_empty());
    assert_eq!(
        worker.edit_lines(1).unwrap_err(),
        crate::CoreError::PageOutOfRange
    );
}

#[test]
fn rotated_page_lines_in_view_space() {
    let ws = open("edit_rotated.pdf");
    for page in 0..2 {
        let result = ws.edit_lines(page).unwrap();
        assert_eq!(result.lines.len(), 1);
        let line = &result.lines[0];
        let chars = &ws.page_text(page).unwrap()[0].chars;
        near(
            line.rect.x,
            chars
                .iter()
                .flat_map(|c| [c.quad.ul.x, c.quad.ur.x, c.quad.ll.x, c.quad.lr.x])
                .fold(f32::INFINITY, f32::min),
        );
        near(
            line.rect.y,
            chars
                .iter()
                .flat_map(|c| [c.quad.ul.y, c.quad.ur.y, c.quad.ll.y, c.quad.lr.y])
                .fold(f32::INFINITY, f32::min),
        );
        near(
            line.baseline,
            if page == 0 {
                ws.sources[0].sizes[0].width - 100.
            } else {
                100.
            },
        );
        assert_eq!(line.status, LineStatus::Editable);
    }
}

#[test]
fn non_right_angle_page_rotation_matches_rounded_rotation() {
    let pdf = inline_text_pdf(100, "Helvetica", false);
    assert_eq!(pdf.load_pdf_page(0).unwrap().rotation().unwrap(), 100);
    let expected = inline_line(&inline_text_pdf(90, "Helvetica", false));
    assert_eq!(expected.status, LineStatus::Editable);
    assert_eq!(inline_line(&pdf), expected);
}

#[test]
fn form_field_text_is_infield() {
    let ws = open("edit_link.pdf");
    let lines = ws.edit_lines(0).unwrap().lines;
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].text, "yazar@example.com");
    assert_eq!(lines[0].status, LineStatus::Editable);
    let pdf = PdfDocument::try_from(ws.sources[0].doc.inner.clone()).unwrap();
    let page = pdf.load_pdf_page(0).unwrap();
    let mut widget = page.widgets().next().unwrap().annotation().object();
    let rect =
        mupdf::Rect::new(65., 75., 250., 110.).transform(&page.ctm().unwrap().invert().unwrap());
    let mut coords = pdf.new_array().unwrap();
    rect.encode_into(&mut coords).unwrap();
    widget.dict_put("Rect", coords).unwrap();
    let doc = Document {
        inner: mupdf::Document::clone(&pdf),
        pages: 1,
    };
    let result = doc.edit_lines(0, doc.page_size(0).unwrap(), 0).unwrap();
    assert_eq!(result.lines[0].status, LineStatus::InField);
    assert_eq!(result.lines[1].status, LineStatus::Editable);
}

#[test]
fn clipping_text_modes_refused() {
    let result = open("redact_textonly_clip.pdf").edit_lines(0).unwrap();
    assert_eq!(
        result
            .lines
            .iter()
            .filter(|l| l.status == LineStatus::ClipText)
            .count(),
        4
    );
}

#[test]
#[ignore]
fn measure_edit_lines_100_pages() {
    let ws = open("redact_100.pdf");
    assert_eq!(ws.list().len(), 100);
    let start = std::time::Instant::now();
    let mut slowest = std::time::Duration::ZERO;
    for n in 0..100 {
        let page_start = std::time::Instant::now();
        std::hint::black_box(ws.edit_lines(n).unwrap());
        slowest = slowest.max(page_start.elapsed());
    }
    let per_page = start.elapsed().as_secs_f64() * 10.;
    println!(
        "{per_page:.3} ms/sayfa, en yavaş {:.3} ms",
        slowest.as_secs_f64() * 1000.
    );
}

fn replacement(ws: &Workspace, page: u32, old: &str, text: &str) -> LineEdit {
    let line = ws
        .edit_lines(page)
        .unwrap()
        .lines
        .into_iter()
        .find(|line| line.text == old)
        .unwrap();
    LineEdit {
        line: line.rect,
        text: text.into(),
        font: line.nearest,
        original: line.original,
        size: line.size,
        bold: line.bold,
        italic: line.italic,
        color: line.color,
    }
}

fn content(ws: &Workspace, page: u32) -> Vec<LineInfo> {
    ws.edit_lines(page).unwrap().lines
}

fn save_edit(ws: &mut Workspace, path: PathBuf) -> crate::SaveOutcome {
    ws.save(
        SaveTarget::As(path),
        BACKUP_LIMIT_BYTES,
        &Default::default(),
        false,
        Default::default(),
    )
    .unwrap()
}

struct EditFiles(PathBuf);

impl EditFiles {
    fn new(test: &str) -> Self {
        let path = std::env::temp_dir().join(format!("yadatas-edit-{}-{test}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn pdf(&self, contents: &str) -> PathBuf {
        let mut pdf = inline_text_pdf(0, "Helvetica", false);
        replace_page_text(&mut pdf, 0, contents);
        let file = self.0.join("input.pdf");
        pdf.save(file.to_str().unwrap()).unwrap();
        file
    }
}

fn replace_page_text(pdf: &mut PdfDocument, number: i32, contents: &str) {
    let stream = Buffer::from_bytes(contents.as_bytes()).unwrap();
    let stream = pdf.add_stream(&stream, None, false).unwrap();
    pdf.find_page(number)
        .unwrap()
        .dict_put("Contents", stream)
        .unwrap();
}

impl Drop for EditFiles {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.0.join("input.pdf"));
        let _ = std::fs::remove_file(self.0.join("output.pdf"));
        let _ = std::fs::remove_dir(&self.0);
    }
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> RectPt {
    RectPt { x, y, w, h }
}

fn draft(ws: &mut Workspace, page: u32, area: RectPt, fill: Fill) {
    ws.apply_draft(DraftOp::Add(vec![(page, area, fill)]))
        .unwrap();
}

fn correct(ws: &mut Workspace, page: u32, old: &str, text: &str) -> crate::ApplyMarkResult {
    ws.edit_line(page, replacement(ws, page, old, text))
        .unwrap()
}

fn refusal(ws: &mut Workspace, edit: LineEdit, reason: EditRefusal) {
    let original = ws.list.clone();
    let before = content(ws, 0);
    let bytes = ws.backup_bytes();
    assert_eq!(
        ws.edit_line(0, edit).unwrap_err(),
        CoreError::EditRefused(reason)
    );
    assert_eq!(ws.list, original);
    assert_eq!(content(ws, 0), before);
    assert_eq!(ws.backup_bytes(), bytes);
}

fn assert_post_erase_refusal(
    mut ws: Workspace,
    old: &str,
    inject: fn(&mut PdfDocument, i32),
    reason: EditRefusal,
) {
    let edit = replacement(&ws, 0, old, "Yeni");
    let mark = edit.clone().into_mark(rect(20., 20., 110., 25.));
    ws.apply_mark(0, MarkOp::Add(mark)).unwrap();
    draft(&mut ws, 0, rect(10., 60., 10., 10.), Fill::Black);
    draft(&mut ws, 0, rect(10., 80., 10., 10.), Fill::White);
    ws.undo().unwrap();

    let pages = ws.list.clone();
    let source_state = |ws: &Workspace| {
        ws.sources.iter().map(|source| {
            (
                source.path.clone(),
                source.stamp,
                source.sizes.clone(),
                source.bytes.clone(),
                source.lineage,
            )
        }).collect::<Vec<_>>()
    };
    let sources = source_state(&ws);
    let path = ws.sources[ws.primary].path.clone();
    let original_bytes = std::fs::read(&path).unwrap();
    let before = content(&ws, 0);
    let links = ws.links(0).unwrap();
    let marks = ws.marks(0).unwrap().marks;
    let drafts = ws.drafts();
    let history_state = |ws: &Workspace| {
        (
            ws.history.can_undo(),
            ws.history.can_redo(),
            ws.history.steps().map(|step| (
                step.pages.clone(),
                Arc::as_ptr(&step.marks),
                Arc::as_ptr(&step.fields),
                Arc::as_ptr(&step.drafts),
                Arc::as_ptr(&step.applied),
                Arc::as_ptr(&step.corrected_sources),
            )).collect::<Vec<_>>(),
        )
    };
    let history = history_state(&ws);
    let hooks = crate::produce::Hooks { after_line_erase: Some(inject), ..Default::default() };

    assert_eq!(
        ws.edit_line_with(0, edit, &hooks).unwrap_err(),
        CoreError::EditRefused(reason)
    );
    assert_eq!(ws.list, pages);
    assert_eq!(source_state(&ws), sources);
    assert_eq!(content(&ws, 0), before);
    assert_eq!(ws.links(0).unwrap(), links);
    assert_eq!(ws.marks(0).unwrap().marks, marks);
    assert_eq!(ws.drafts(), drafts);
    assert_eq!(history_state(&ws), history);
    assert_eq!(std::fs::read(path).unwrap(), original_bytes);
}

const GLYPH_HOOK_TEXT: &str = "BT /F1 12 Tf 60 80 Td (AB) Tj 0 45 Td (N) Tj ET";

#[test]
fn post_erase_missing_neighbour_glyph_refuses() {
    let files = EditFiles::new("missing-neighbour");
    let ws = Workspace::open(files.pdf(GLYPH_HOOK_TEXT), None).unwrap();
    assert_post_erase_refusal(
        ws,
        "AB",
        |doc, page| {
            assert_eq!(inline_line(doc).text, "N");
            replace_page_text(doc, page, "");
        },
        EditRefusal::NeighbourGlyphs,
    );
}

#[test]
fn post_erase_leftover_line_glyph_refuses() {
    let files = EditFiles::new("leftover-glyph");
    let ws = Workspace::open(files.pdf(GLYPH_HOOK_TEXT), None).unwrap();
    assert_post_erase_refusal(
        ws,
        "AB",
        |doc, page| {
            assert_eq!(inline_line(doc).text, "N");
            replace_page_text(doc, page, "BT /F1 12 Tf 60 80 Td (A) Tj 0 45 Td (N) Tj ET");
        },
        EditRefusal::NeighbourGlyphs,
    );
}

#[test]
fn post_erase_changed_link_target_refuses() {
    assert_post_erase_refusal(
        open("edit_link.pdf"),
        "yazar@example.com",
        |doc, page| {
            let annots = crate::produce::annots(&doc.find_page(page).unwrap()).unwrap();
            let mut action = annots.iter().filter_map(|annot| annot.get_dict("A").unwrap())
                .find(|action| action.get_dict("URI").unwrap().is_some()).unwrap();
            action.dict_put("URI", doc.new_string("mailto:degisti@example.com").unwrap()).unwrap();
        },
        EditRefusal::AnnotsChanged,
    );
}

#[test]
fn edit_is_one_history_step_undo_restores_line() {
    let mut ws = open("edit_basic.pdf");
    let before = content(&ws, 0);
    let original = replacement(&ws, 0, "Times satiri", "Times satiri");
    assert!(ws.edit_line(0, original.clone()).unwrap().marks.is_empty());
    assert!(ws.undo().is_none());
    let result = correct(&mut ws, 0, "Times satiri", "Yeni satir");
    assert!(
        matches!(&result.marks[0].mark, Mark::TextBox { bake: true, text, .. } if text == "Yeni satir")
    );
    assert!(ws.applied.is_empty());
    assert!(content(&ws, 0)
        .iter()
        .all(|line| line.text != "Times satiri"));
    ws.undo().unwrap();
    assert_eq!(content(&ws, 0), before);
    assert!(ws.marks(0).unwrap().marks.is_empty());
    assert!(ws.undo().is_none());
    ws.edit_line(0, original).unwrap();
    ws.redo().unwrap();
    assert_eq!(ws.marks(0).unwrap().marks, result.marks);
}

#[test]
fn edit_leaves_other_drafts_pending() {
    let mut ws = open("edit_rotated.pdf");
    let before = content(&ws, 1);
    draft(&mut ws, 1, before[0].rect, Fill::Black);
    let pending = ws.drafts();
    correct(&mut ws, 0, "Duz satir 90", "Yeni");
    assert_eq!(ws.drafts(), pending);
    assert_eq!(content(&ws, 1), before);
    assert!(ws.erase().unwrap().drafts.is_empty());
    assert!(content(&ws, 1).is_empty());
    assert!(ws.has_unsaved_erasures());
}

#[test]
fn link_over_line_survives_edit() {
    let files = EditFiles::new("link");
    let mut ws = open("edit_link.pdf");
    let before = ws.links(0).unwrap();
    assert_eq!(
        before[0].target,
        crate::LinkTarget::Uri("mailto:yazar@example.com".into())
    );
    let result = correct(&mut ws, 0, "yazar@example.com", "yeni@example.com");
    assert_eq!(ws.links(0).unwrap(), before);
    assert!(result
        .marks
        .iter()
        .any(|m| matches!(&m.mark, Mark::TextBox { text, bake: false, .. } if text == "Aciklama")));
    save_edit(&mut ws, files.0.join("output.pdf"));
    assert_eq!(ws.links(0).unwrap(), before);
}

#[test]
fn transparent_widget_value_survives_edit() {
    let files = EditFiles::new("widget");
    let mut ws = open("edit_link.pdf");
    let field = ws.fields(0).unwrap().fields.remove(0);
    ws.set_field(0, field.obj, FieldValue::Text("Bekleyen deger".into()))
        .unwrap();
    correct(&mut ws, 0, "yazar@example.com", "yeni");
    assert_eq!(
        ws.fields(0).unwrap().fields[0].value,
        FieldValue::Text("Bekleyen deger".into())
    );
    save_edit(&mut ws, files.0.join("output.pdf"));
    assert_eq!(
        ws.fields(0).unwrap().fields[0].value,
        FieldValue::Text("Bekleyen deger".into())
    );
}

#[test]
fn tight_lines_keep_neighbour_or_refuse() {
    let mut ws = open("edit_tight.pdf");
    let before = content(&ws, 0);
    let glyph_lines = |ws: &Workspace| {
        let page = ws.list[0];
        let source = &ws.sources[page.source as usize];
        crate::redact::frame_lines_with(
            &source.doc,
            source.sizes[page.page as usize],
            page.page,
            false,
        )
        .unwrap()
        .0
    };
    let before_glyphs = glyph_lines(&ws);
    let edit = replacement(&ws, 0, "Alt satir", "Yeni");
    match ws.edit_line(0, edit) {
        Ok(_) => {
            let after = glyph_lines(&ws);
            let remaining: Vec<_> = before_glyphs
                .into_iter()
                .filter(|line| line.chars.iter().map(|ch| ch.c).collect::<String>() != "Alt satir")
                .collect();
            assert_eq!(remaining.len() + 1, before.len());
            assert_eq!(after.len(), remaining.len());
            for (line, previous) in after.iter().zip(remaining) {
                assert_eq!(line.chars.len(), previous.chars.len());
                for (ch, old) in line.chars.iter().zip(previous.chars) {
                    assert_eq!(ch.c, old.c);
                    let corners = |q: crate::QuadPt| [q.ul, q.ur, q.ll, q.lr];
                    for (point, expected) in corners(ch.quad).into_iter().zip(corners(old.quad)) {
                        assert!((point.x - expected.x).abs() <= 0.01);
                        assert!((point.y - expected.y).abs() <= 0.01);
                    }
                }
            }
        }
        Err(CoreError::EditRefused(EditRefusal::NeighbourGlyphs)) => {
            assert_eq!(content(&ws, 0), before);
            assert!(ws.undo().is_none());
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn empty_or_whitespace_text_only_erases() {
    for text in ["", " \t\n "] {
        let mut ws = open("edit_basic.pdf");
        assert!(correct(&mut ws, 0, "Times satiri", text).marks.is_empty());
        assert!(content(&ws, 0)
            .iter()
            .all(|line| line.text != "Times satiri"));
        assert!(ws.applied.is_empty());
        assert!(ws.has_unsaved_erasures());
    }
}

#[test]
fn pasted_unsupported_text_refused() {
    let mut ws = open("edit_basic.pdf");
    for (text, reason) in [
        ("العربية", EditRefusal::ComplexScript),
        ("\u{10ffff}", EditRefusal::MissingGlyph),
    ] {
        let edit = replacement(&ws, 0, "Times satiri", text);
        refusal(&mut ws, edit, reason);
    }
    assert!(ws.undo().is_none());
}

const ADA_AVA: &str = "BT /F1 12 Tf 60 140 Td (Ada) Tj 0 -50 Td (Ava) Tj ET";

#[test]
fn redacted_area_refused() {
    let files = EditFiles::new("redacted-area");
    let mut ws = Workspace::open(
        files.pdf("BT /F1 12 Tf 60 140 Td (Ava) Tj 75 0 Td (Ada) Tj ET"),
        None,
    )
    .unwrap();
    draft(&mut ws, 0, rect(131., 42., 30., 27.), Fill::Black);
    ws.erase().unwrap();
    let edit = replacement(&ws, 0, "Ava", "Biraz daha uzun bir metin");
    refusal(&mut ws, edit, EditRefusal::RedactedArea);
}

#[test]
fn redacted_string_cannot_be_rewritten() {
    let files = EditFiles::new("redacted-string");
    let mut ws = Workspace::open(files.pdf(ADA_AVA), None).unwrap();
    draft(&mut ws, 0, rect(55., 42., 32., 27.), Fill::Black);
    ws.erase().unwrap();
    let edit = replacement(&ws, 0, "Ava", "bir aDA");
    refusal(&mut ws, edit, EditRefusal::RedactedString);
    ws.undo().unwrap();
    ws.apply_draft(DraftOp::Delete(vec![ws.drafts()[0].id]))
        .unwrap();
    correct(&mut ws, 0, "Ava", "bir aDA");
    ws.undo().unwrap();
    assert!(content(&ws, 0).iter().any(|line| line.text == "Ava"));
}

#[test]
fn later_redaction_drops_edit_expectation() {
    for (case, area) in [
        ("touch", rect(55., 42., 38., 80.)),
        ("disjoint", rect(55., 42., 38., 27.)),
    ] {
        let files = EditFiles::new(case);
        let mut ws = Workspace::open(files.pdf(ADA_AVA), None).unwrap();
        correct(&mut ws, 0, "Ava", "Ada");
        draft(&mut ws, 0, area, Fill::Black);
        let before = ws.list.clone();
        let pending = ws.drafts();
        let marks = ws.marks(0).unwrap().marks;
        assert_eq!(ws.erase().unwrap_err(), CoreError::CorrectionPending);
        assert_eq!(ws.list, before);
        assert_eq!(ws.drafts(), pending);
        assert_eq!(ws.marks(0).unwrap().marks, marks);
        assert_eq!(ws.redacted_counts(), (0, 0));
        assert_eq!(content(&ws, 0)[0].text, "Ada");
        assert!(ws.erase_confirmed().unwrap().drafts.is_empty());
        assert!(ws.marks(0).unwrap().marks.is_empty());
        assert_eq!(ws.redacted_counts(), (1, 1));
        ws.undo().unwrap();
        assert_eq!(ws.marks(0).unwrap().marks.len(), 1);
        ws.redo().unwrap();
        save_edit(&mut ws, files.0.join("output.pdf"));
        assert!(content(&ws, 0).is_empty());
    }
}

#[test]
fn later_redaction_keeps_unaffected_correction_without_confirmation() {
    let files = EditFiles::new("unaffected-correction");
    let mut ws = Workspace::open(files.pdf(ADA_AVA), None).unwrap();
    correct(&mut ws, 0, "Ava", "Ece");
    draft(&mut ws, 0, rect(55., 42., 38., 27.), Fill::Black);
    let marks = ws.marks(0).unwrap().marks;
    assert!(ws.erase().unwrap().drafts.is_empty());
    assert_eq!(ws.marks(0).unwrap().marks, marks);
    assert_eq!(ws.redacted_counts(), (1, 0));
}

#[test]
fn correction_probe_error_reports_reordered_list_index() {
    let mut ws = open("redact_actualtext.pdf");
    ws.apply(vec![ws.list[1], ws.list[0]]).unwrap();
    let page = ws.list[1];
    let missing_page = PdfDocument::new();
    // Kaynak sayfası yüklenemezse hata listedeki sırayı taşımalı.
    assert_eq!(
        crate::redact_graph::unreachable_text_in(&missing_page, page.page as i32, 1, &[rect(72., 131., 8., 15.)]),
        Err(CoreError::RedactFailed(1))
    );
}

#[test]
fn correction_after_redaction_keeps_only_surviving_glyphs_in_2c_check() {
    let files = EditFiles::new("after-redaction");
    let mut ws = Workspace::open(files.pdf(ADA_AVA), None).unwrap();
    draft(&mut ws, 0, rect(55., 42., 38., 27.), Fill::Black);
    ws.erase().unwrap();
    correct(&mut ws, 0, "Ava", "Ece");
    assert_eq!(ws.redacted_counts(), (1, 0));
    assert!(save_edit(&mut ws, files.0.join("output.pdf")).redaction_verified);
    assert_eq!(content(&ws, 0)[0].text, "Ece");
}

#[test]
fn correction_prunes_old_named_actualtext_from_save_and_recovery() {
    let files = EditFiles::new("correction-named-actualtext");
    let mut input = inline_text_pdf(0, "Helvetica", false);
    input.new_page((300., 200.)).unwrap();
    let mut first = input.find_page(0).unwrap();
    let mut resources = first.get_dict("Resources").unwrap().unwrap();
    let properties = input.new_object_from_str("<< /Old << /ActualText (Private alternate) >> /Keep << /ActualText (Public alternate) >> >>").unwrap();
    resources.dict_put("Properties", properties).unwrap();
    first.get_dict("Parent").unwrap().unwrap().dict_put("Resources", resources).unwrap();
    first.dict_delete("Resources").unwrap();
    input.find_page(1).unwrap().dict_delete("Resources").unwrap();
    replace_page_text(&mut input, 0, "/Span /Old BDC BT /F1 12 Tf 60 80 Td (Eski satir) Tj ET EMC");
    replace_page_text(&mut input, 1, "/Span /Keep BDC BT /F1 12 Tf 60 80 Td (Diger satir) Tj ET EMC");
    let path = files.0.join("input.pdf");
    input.save(path.to_str().unwrap()).unwrap();
    let mut ws = Workspace::open(path, None).unwrap();
    correct(&mut ws, 0, "Eski satir", "Yeni satir");
    let output = files.0.join("output.pdf");
    ws.write_recovery(&output).unwrap();
    let check = || {
        assert!(crate::redact_save_tests::leaks(&output, None, "Private alternate", None).is_empty());
        assert!(!crate::redact_save_tests::leaks(&output, None, "Public alternate", None).is_empty());
    };
    check();
    save_edit(&mut ws, output.clone());
    check();
}

#[test]
fn correction_accepts_shared_layer_properties_with_resourceless_form() {
    let files = EditFiles::new("correction-layer-properties");
    let mut input = inline_text_pdf(0, "Helvetica", false);
    input.new_page((300., 200.)).unwrap();
    let mut resources = input.find_page(0).unwrap().get_dict("Resources").unwrap().unwrap();
    let layer = input.new_object_from_str("<< /Type /OCG /Name (Katman) >>").unwrap();
    let layer = input.add_object(&layer).unwrap();
    let mut properties = input.new_dict().unwrap();
    properties.dict_put("Layer", layer).unwrap();
    resources.dict_put("Properties", input.add_object(&properties).unwrap()).unwrap();
    let form = input.new_object_from_str("<< /Type /XObject /Subtype /Form /BBox [0 0 300 200] >>").unwrap();
    let stream = mupdf::Buffer::from_bytes(b"BT /F1 12 Tf 60 80 Td (Korunan satir) Tj ET").unwrap();
    let form = input.add_stream(&stream, Some(&form), false).unwrap();
    let mut forms = input.new_dict().unwrap();
    forms.dict_put("F", form).unwrap();
    resources.dict_put("XObject", forms).unwrap();
    let resources = input.add_object(&resources).unwrap();
    for page in 0..2 {
        input.find_page(page).unwrap().dict_put("Resources", resources.clone()).unwrap();
    }
    replace_page_text(&mut input, 0, "/OC /Layer BDC BT /F1 12 Tf 60 80 Td (Eski satir) Tj ET EMC");
    replace_page_text(&mut input, 1, "/OC /Layer BDC /F Do EMC");
    let path = files.0.join("input.pdf");
    input.save(path.to_str().unwrap()).unwrap();

    let mut ws = Workspace::open(path, None).unwrap();
    correct(&mut ws, 0, "Eski satir", "Yeni satir");
    save_edit(&mut ws, files.0.join("output.pdf"));
    assert_eq!(content(&ws, 0)[0].text, "Yeni satir");
    assert_eq!(content(&ws, 1)[0].text, "Korunan satir");
}

#[test]
fn correction_keeps_malformed_annots_on_unselected_page() {
    let files = EditFiles::new("correction-malformed-annots");
    let mut input = inline_text_pdf(0, "Helvetica", false);
    let mal = input.new_object_from_str("<< /Keep (malformed annotation entry) >>").unwrap();
    let mut second = input.new_page((300., 200.)).unwrap().object();
    second.dict_put("Annots", mal).unwrap();
    let path = files.0.join("input.pdf");
    input.save(path.to_str().unwrap()).unwrap();
    let mut ws = Workspace::open(path, None).unwrap();
    correct(&mut ws, 0, "Ornek satir", "Yeni");
    let output = files.0.join("output.pdf");
    save_edit(&mut ws, output.clone());
    let pdf = PdfDocument::open(output.to_str().unwrap()).unwrap();
    let raw = pdf.find_page(1).unwrap().get_dict("Annots").unwrap().unwrap();
    assert_eq!(raw.get_dict("Keep").unwrap().unwrap().as_bytes().unwrap(), b"malformed annotation entry");
}

#[test]
fn tagged_redaction_then_correction_saves_without_leaking_or_reusing_span_name() {
    let files = EditFiles::new("tagged-erase-correction");
    let mut input = PdfDocument::open(fixture("redact_actualtext.pdf").to_str().unwrap()).unwrap();
    let stream = input.find_page(0).unwrap().get_dict("Contents").unwrap().unwrap().read_stream().unwrap();
    let contents = String::from_utf8(stream).unwrap().replace("(Adli ozellik) Tj ET", "(Adli ozellik) Tj 0 -20 Td (Korunan) Tj ET");
    replace_page_text(&mut input, 0, &contents);
    let path = files.0.join("input.pdf");
    input.save(path.to_str().unwrap()).unwrap();
    let mut ws = Workspace::open(path, None).unwrap();
    draft(&mut ws, 0, rect(72., 211., 8., 15.), Fill::White);
    ws.erase().unwrap();
    let spans: Vec<_> = ws.applied[0].touched.chunks_exact(3).filter(|span| span[0] == 0)
        .map(|span| format!("YadatasSpan{}", span[1])).collect();
    assert_eq!(spans.len(), 1);
    let edit = replacement(&ws, 0, "Adli ozellik", "Yeni");
    let hooks = crate::produce::Hooks {
        after_line_erase: Some(|doc, _| assert!(doc.take_touched_spans().unwrap().is_empty())),
        ..Default::default()
    };
    ws.edit_line_with(0, edit, &hooks).unwrap();
    let output = files.0.join("output.pdf");
    assert!(save_edit(&mut ws, output.clone()).redaction_verified);
    assert!(crate::redact_save_tests::leaks(&output, None, "Satir ici", None).is_empty());
    let pdf = PdfDocument::open(output.to_str().unwrap()).unwrap();
    let page = pdf.load_page(0).unwrap();
    assert!(!page.search("Yeni", 1).unwrap().is_empty());
    assert!(!page.search("Korunan", 1).unwrap().is_empty());
    let properties = pdf.find_page(0).unwrap().get_dict_inheritable("Resources").unwrap().unwrap().get_dict("Properties").unwrap().unwrap();
    let stripped: Vec<_> = (0..properties.dict_len().unwrap() as i32).filter_map(|i| {
        let key = properties.get_dict_key(i).unwrap().unwrap();
        let name = String::from_utf8(key.as_name().unwrap()).unwrap();
        let value = properties.get_dict_val(i).unwrap().unwrap();
        (name.starts_with("YadatasSpan") && value.get_dict("ActualText").unwrap().is_none()).then_some(name)
    }).collect();
    assert!(stripped.contains(&spans[0]));
    assert!(stripped.iter().any(|name| *name != spans[0]));
}

#[test]
fn textonly_erases_an_area_with_visible_and_invisible_glyphs() {
    let files = EditFiles::new("mixed-visibility");
    let mut ws = Workspace::open(files.pdf("BT /F1 12 Tf 60 140 Td (Gorunur) Tj 60 0 Td 3 Tr (Gizli) Tj ET"), None).unwrap();
    assert!(!ws.search("Gorunur", 0, 1, 1).unwrap().is_empty());
    assert!(!ws.search("Gizli", 0, 1, 1).unwrap().is_empty());
    draft(&mut ws, 0, rect(55., 42., 106., 27.), Fill::TextOnly);
    ws.erase().unwrap();
    assert!(save_edit(&mut ws, files.0.join("output.pdf")).redaction_verified);
    assert!(ws.page_text(0).unwrap().is_empty());
}

/// Metin nesnesi içinde `q`/`Q` desteklenmez: düzeltmenin silme adımı da reddeder.
#[test]
fn correction_refuses_content_the_filter_may_misread() {
    let files = EditFiles::new("correction-anomaly");
    let mut ws = Workspace::open(files.pdf("BT /F1 12 Tf 60 140 Td q Q (Eski satir) Tj ET"), None).unwrap();
    let edit = replacement(&ws, 0, "Eski satir", "Yeni");
    assert_eq!(ws.edit_line(0, edit).unwrap_err(), CoreError::RedactUnsupportedContent(0));
}

#[test]
fn edit_on_duplicate_page_applies_to_all() {
    let mut ws = open("edit_basic.pdf");
    let page = ws.list[0];
    ws.apply(vec![page, page]).unwrap();
    let result = correct(&mut ws, 1, "Times satiri", "Yeni");
    assert_eq!(ws.list[0], ws.list[1]);
    assert_eq!(ws.marks(0).unwrap().marks, result.marks);
    assert!(content(&ws, 0)
        .iter()
        .all(|line| line.text != "Times satiri"));
}

#[test]
fn edited_copy_is_base_with_foreign_page() {
    for (case, text) in [("base-box", "Yeni"), ("base-empty", "")] {
        let files = EditFiles::new(case);
        let mut ws = open("edit_link.pdf");
        let foreign = ws.add_source(fixture("small.pdf"), None).unwrap().source;
        ws.apply(vec![
            crate::PageRef {
                source: foreign,
                page: 1,
                rotation: 0,
            },
            ws.list[0],
        ])
        .unwrap();
        correct(&mut ws, 1, "yazar@example.com", text);
        assert_eq!(ws.base_source(ws.list()), ws.list[1].source);
        assert!(!save_edit(&mut ws, files.0.join("output.pdf"))
            .warnings
            .contains(&crate::WriteWarning::FormFieldsDropped));
        assert_eq!(
            ws.fields(1).unwrap().fields[0].value,
            FieldValue::Text("Deger".into())
        );
    }
}

#[test]
fn foreign_page_edit_keeps_fields_dropped_warning() {
    let files = EditFiles::new("foreign");
    let mut ws = open("small.pdf");
    let foreign = ws
        .add_source(fixture("edit_link.pdf"), None)
        .unwrap()
        .source;
    ws.apply(vec![
        ws.list[0],
        crate::PageRef {
            source: foreign,
            page: 0,
            rotation: 0,
        },
    ])
    .unwrap();
    correct(&mut ws, 1, "yazar@example.com", "Yeni");
    assert_eq!(ws.base_source(ws.list()), ws.primary as u32);
    assert!(save_edit(&mut ws, files.0.join("output.pdf"))
        .warnings
        .contains(&crate::WriteWarning::FormFieldsDropped));
    assert!(ws.fields(1).unwrap().fields.is_empty());
}

#[test]
fn merge_blocked_with_unsaved_edit() {
    let files = EditFiles::new("merge");
    let mut ws = open("edit_basic.pdf");
    correct(&mut ws, 0, "Times satiri", "");
    let target = files.0.join("output.pdf");
    assert_eq!(
        ws.merge(vec![0], target.clone()).unwrap_err(),
        CoreError::EditPending
    );
    assert!(!target.exists());
    ws.undo().unwrap();
    assert!(!ws.has_unsaved_erasures());
}

#[test]
fn moving_bake_box_into_redacted_area_refused() {
    let files = EditFiles::new("move");
    let mut ws = Workspace::open(files.pdf(ADA_AVA), None).unwrap();
    draft(&mut ws, 0, rect(55., 42., 38., 27.), Fill::Black);
    ws.erase().unwrap();
    let before = correct(&mut ws, 0, "Ava", "Ece").marks.remove(0);
    let mut moved = before.mark.clone();
    let Mark::TextBox { rect, .. } = &mut moved else {
        panic!()
    };
    rect.y = 49.;
    assert_eq!(
        ws.apply_mark(0, MarkOp::Update(before.id, moved))
            .unwrap_err(),
        CoreError::EditRefused(EditRefusal::RedactedArea)
    );
    assert_eq!(ws.marks(0).unwrap().marks, vec![before]);
}

#[test]
fn pending_correction_keeps_source_font_after_standard_selection() {
    let mut ws = open("edit_basic.pdf");
    let line = ws.edit_lines(0).unwrap().lines.into_iter().find(|line| line.text == "Garamond satiri").unwrap();
    let source = line.correction_font.unwrap();
    assert_eq!(source.name, "Garamond");
    assert_eq!(source.nearest, line.nearest);
    for (i, (bold, italic)) in [(false, false), (true, false), (false, true), (true, true)].into_iter().enumerate() {
        assert_eq!(source.refusals[i], crate::fonts::resolve_original(&source.name, bold, italic).err());
    }
    let mut edit = replacement(&ws, 0, "Garamond satiri", "Yeni metin");
    edit.font = FontName::Arial;
    edit.original = None;
    let first = ws.edit_line(0, edit).unwrap();
    let pending = &first.marks[0];
    assert_eq!(pending.correction_font.as_deref(), Some(&source));
    let mut mark = pending.mark.clone();
    let Mark::TextBox { text, .. } = &mut mark else { panic!() };
    *text = "Bir daha".into();
    ws.apply_mark(0, MarkOp::Update(pending.id, mark)).unwrap();
    assert_eq!(ws.marks(0).unwrap().marks[0].correction_font.as_deref(), Some(&source));
}

#[test]
fn edit_line_warns_when_original_style_is_missing() {
    let mut ws = open("edit_basic.pdf");
    let mut edit = replacement(&ws, 0, "Times satiri", "Yeni");
    edit.original = Some("Cambria Math".into());
    edit.bold = true;
    let result = ws.edit_line(0, edit).unwrap();
    assert_eq!(result.font_warning, Some(FontRefusal::StyleMissing));
}

#[test]
fn mark_add_warns_when_original_style_is_missing() {
    let mut ws = open("edit_basic.pdf");
    let mut edit = replacement(&ws, 0, "Times satiri", "Yeni");
    edit.original = Some("Cambria Math".into());
    edit.bold = true;
    let rect = edit.line;
    let mark = edit.into_mark(rect);
    let result = ws.apply_mark(0, MarkOp::Add(mark)).unwrap();
    assert_eq!(result.font_warning, Some(FontRefusal::StyleMissing));
}

#[test]
fn mark_update_warns_when_original_style_is_missing() {
    let mut ws = open("edit_basic.pdf");
    let mut edit = replacement(&ws, 0, "Times satiri", "Yeni");
    edit.original = Some("Cambria Math".into());
    let result = ws.edit_line(0, edit).unwrap();
    assert_eq!(result.font_warning, None);

    let mut placed = result.marks.into_iter().find(|placed| {
        matches!(&placed.mark, Mark::TextBox { bake: true, .. })
    }).unwrap();
    let Mark::TextBox { bold, .. } = &mut placed.mark else { unreachable!() };
    *bold = true;
    let result = ws.apply_mark(0, MarkOp::Update(placed.id, placed.mark)).unwrap();
    assert_eq!(result.font_warning, Some(FontRefusal::StyleMissing));

    let mut standard = result.marks.into_iter().find(|mark| mark.id == placed.id).unwrap().mark;
    let Mark::TextBox { original, .. } = &mut standard else { unreachable!() };
    *original = None;
    let result = ws.apply_mark(0, MarkOp::Update(placed.id, standard)).unwrap();
    assert_eq!(result.font_warning, None);
}

#[test]
fn refinish_does_not_erase_again() {
    let mut ws = open("edit_basic.pdf");
    let before = correct(&mut ws, 0, "Times satiri", "Yeni").marks.remove(0);
    let source = ws.list[0].source;
    let bytes = ws.backup_bytes();
    let mut updated = before.mark.clone();
    let Mark::TextBox { text, .. } = &mut updated else {
        panic!()
    };
    *text = "العربية".into();
    assert_eq!(
        ws.apply_mark(0, MarkOp::Update(before.id, updated.clone()))
            .unwrap_err(),
        CoreError::EditRefused(EditRefusal::ComplexScript)
    );
    assert_eq!(ws.marks(0).unwrap().marks, vec![before.clone()]);
    let Mark::TextBox { text, .. } = &mut updated else {
        panic!()
    };
    *text = "İkinci".into();
    let result = ws
        .apply_mark(0, MarkOp::Update(before.id, updated))
        .unwrap();
    assert!(
        matches!(&result.marks[0].mark, Mark::TextBox { bake: true, text, .. } if text == "İkinci")
    );
    assert_eq!(ws.backup_bytes(), bytes);
    assert_eq!(ws.list[0].source, source);
    let mut blank = result.marks[0].mark.clone();
    let Mark::TextBox { text, .. } = &mut blank else {
        panic!()
    };
    *text = " ".into();
    assert!(ws
        .apply_mark(0, MarkOp::Update(before.id, blank))
        .unwrap()
        .marks
        .is_empty());
    assert_eq!(ws.list[0].source, source);
    assert!(content(&ws, 0)
        .iter()
        .all(|line| line.text != "Times satiri"));
}

#[test]
fn resized_correction_saves_at_original_baseline() {
    let files = EditFiles::new("baseline-update");
    let mut ws = Workspace::open(files.pdf("BT /F1 12 Tf 60 80 Td (Eski) Tj ET"), None).unwrap();
    let baseline = content(&ws, 0)[0].baseline;
    let corrected = correct(&mut ws, 0, "Eski", "Yeni").marks.remove(0);
    let mut updated = corrected.mark;
    let Mark::TextBox { size, .. } = &mut updated else {
        panic!()
    };
    *size = 24.;
    ws.apply_mark(0, MarkOp::Update(corrected.id, updated)).unwrap();

    let output = files.0.join("output.pdf");
    save_edit(&mut ws, output.clone());
    let reopened = Workspace::open(output, None).unwrap();
    let lines = content(&reopened, 0);
    assert_eq!(lines[0].text, "Yeni");
    near(lines[0].size, 24.);
    assert!(
        (lines[0].baseline - baseline).abs() <= 0.5,
        "baseline {} != {baseline}",
        lines[0].baseline
    );
}

#[test]
fn correction_wraps_to_two_lines_and_saves_at_original_baseline() {
    let files = EditFiles::new("wrap");
    let mut ws = Workspace::open(files.pdf("BT /F1 12 Tf 245 80 Td (Eski) Tj ET"), None).unwrap();
    let result = correct(&mut ws, 0, "Eski", "Merhaba Yadatas");
    let Mark::TextBox { rect, .. } = result.marks[0].mark else {
        panic!()
    };
    assert!(rect.h > 24.);
    near(rect.x, 245.);
    near(rect.x + rect.w, 300.);
    save_edit(&mut ws, files.0.join("output.pdf"));
    let lines = content(&ws, 0);
    assert_eq!(
        lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>(),
        ["Merhaba", "Yadatas"]
    );
    near(lines[0].baseline, 120.);
    near(lines[1].baseline, 134.4);
}

#[test]
fn wrapped_correction_saves_over_the_line_below() {
    let files = EditFiles::new("wrap-over-line");
    let mut ws = Workspace::open(files.pdf("BT /F1 12 Tf 245 80 Td (Eski) Tj 26 -21 Td (Alt) Tj ET"), None).unwrap();
    let below = content(&ws, 0).into_iter().find(|line| line.text == "Alt").unwrap();
    let result = correct(&mut ws, 0, "Eski", "Merhaba Yadatas");
    let Mark::TextBox { rect, .. } = result.marks[0].mark else { panic!() };
    assert!(below.rect.y < rect.y + rect.h && below.rect.x < rect.x + rect.w);
    save_edit(&mut ws, files.0.join("output.pdf"));
    let lines = content(&ws, 0);
    let text = lines.iter().map(|line| line.text.as_str()).collect::<Vec<_>>().join(" ");
    for expected in ["Alt", "Merhaba", "Yadatas"] {
        assert!(text.contains(expected), "{text}");
    }
    assert!(!text.contains("Eski"));
}

#[test]
fn correction_with_no_room_refuses_before_erase() {
    for (case, contents, text, size) in [
        ("right", "BT /F1 4 Tf 295 80 Td (i) Tj ET", "W", 48.),
        (
            "bottom",
            "BT /F1 12 Tf 245 5 Td (Eski) Tj ET",
            "Merhaba Yadatas",
            12.,
        ),
    ] {
        let files = EditFiles::new(case);
        let mut ws = Workspace::open(files.pdf(contents), None).unwrap();
        let old = content(&ws, 0)[0].text.clone();
        let mut edit = replacement(&ws, 0, &old, text);
        edit.size = size;
        refusal(&mut ws, edit, EditRefusal::NoRoom);
        assert!(ws.undo().is_none());
    }
}

#[test]
fn rotated_correction_saves_at_original_baseline() {
    let files = EditFiles::new("rotated");
    let mut ws = open("edit_rotated.pdf");
    for (i, old) in ["Duz satir 90", "Duz satir 270"].into_iter().enumerate() {
        correct(&mut ws, i as u32, old, "Yeni satir");
    }
    save_edit(&mut ws, files.0.join("output.pdf"));
    for (i, expected) in [ws.sources[ws.primary].sizes[0].width - 100., 100.]
        .into_iter()
        .enumerate()
    {
        let lines = content(&ws, i as u32);
        assert_eq!(lines[0].text, "Yeni satir");
        near(lines[0].baseline, expected);
    }
}

#[test]
#[ignore]
fn edit_100_pages_timing() {
    let worker = crate::DocWorker::spawn(fixture("redact_100.pdf"), None).unwrap();
    let line = worker
        .edit_lines(0)
        .unwrap()
        .lines
        .into_iter()
        .find(|line| line.status == LineStatus::Editable)
        .unwrap();
    let edit = LineEdit {
        line: line.rect,
        text: "Duzeltilen satir".into(),
        font: line.nearest,
        original: line.original,
        size: line.size,
        bold: line.bold,
        italic: line.italic,
        color: line.color,
    };
    let start = std::time::Instant::now();
    worker.edit_line(0, edit).unwrap();
    println!(
        "100 sayfalı belgede tek düzeltme: {:.3} ms",
        start.elapsed().as_secs_f64() * 1000.
    );
}

/// Sayfanın başka yerindeki alışılmadık genişlikli yazı tipi düzeltmeyi engellemez.
#[test]
fn correction_beside_negative_width_font_keeps_it() {
    let files = EditFiles::new("correction-negative-width");
    let path = files.pdf("BT /F1 12 Tf 60 140 Td (Eski satir) Tj /F2 12 Tf 0 -40 Td (Diger) Tj ET");
    let pdf = PdfDocument::open(path.to_str().unwrap()).unwrap();
    let mut fonts = pdf.find_page(0).unwrap().get_dict_inheritable("Resources").unwrap().unwrap().get_dict("Font").unwrap().unwrap();
    let mut widths = pdf.new_array().unwrap();
    for _ in 32..127 {
        widths.array_push(pdf.new_int(-500).unwrap()).unwrap();
    }
    let mut font = pdf.new_dict().unwrap();
    for (key, value) in [("Type", "Font"), ("Subtype", "Type1"), ("BaseFont", "Helvetica")] {
        font.dict_put(key, pdf.new_name(value).unwrap()).unwrap();
    }
    font.dict_put("FirstChar", pdf.new_int(32).unwrap()).unwrap();
    font.dict_put("LastChar", pdf.new_int(126).unwrap()).unwrap();
    font.dict_put("Widths", widths).unwrap();
    fonts.dict_put("F2", font).unwrap();
    let out = files.0.join("output.pdf");
    pdf.save(out.to_str().unwrap()).unwrap();
    let mut ws = Workspace::open(out, None).unwrap();
    let edit = replacement(&ws, 0, "Eski satir", "Yeni");
    ws.edit_line(0, edit).unwrap();
    let text: String = ws.page_text(0).unwrap().iter().flat_map(|l| &l.chars).map(|c| c.c).collect();
    assert!(!text.contains("Eski") && text.contains("Diger"), "{text}");
}
