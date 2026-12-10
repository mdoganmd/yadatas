use pdf_core::{
    Anchor, DocWorker, FontName, Keep, PageInfo, Placement, Scope, TextStyle, Watermark,
    WatermarkContent,
};
use std::path::PathBuf;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn watermark() -> PageInfo {
    PageInfo {
        watermark: Some(Watermark {
            content: WatermarkContent::Text {
                text: "İğdır Şube".into(),
                style: TextStyle {
                    font: FontName::Arial,
                    size_pt: 36.,
                    color: [200, 0, 0],
                },
                opacity: 0.8,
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

#[test]
fn no_page_info_render_unchanged() {
    let w = DocWorker::spawn(fixture("small.pdf"), None).unwrap();
    let original = w.render_screen(0, 1., 0).unwrap();
    let direct = pdf_core::Document::open(&fixture("small.pdf"), None)
        .unwrap()
        .render_page(0, 1.)
        .unwrap();
    assert_eq!(
        (original.width, original.height),
        (direct.width, direct.height)
    );
    assert_eq!(original.rgba, direct.rgba);
    let keys = w.info().render_keys;
    w.set_page_info(watermark()).unwrap();
    assert_ne!(w.render_screen(0, 1., 0).unwrap().rgba, original.rgba);
    w.set_page_info(PageInfo::default()).unwrap();
    assert_eq!(w.render_screen(0, 1., 0).unwrap().rgba, original.rgba);
    assert_eq!(w.info().render_keys, keys);
}

#[test]
fn late_preview_ignored_after_cancel() {
    let w = DocWorker::spawn(fixture("small.pdf"), None).unwrap();
    let original = w.info();
    let preview = w.set_page_info_preview(watermark(), 1).unwrap();
    assert_ne!(preview.render_keys, original.render_keys);
    assert_eq!(preview.keys, original.keys);
    w.clear_page_info_preview(2).unwrap();
    w.set_page_info_preview(watermark(), 1).unwrap();
    assert_eq!(w.info().render_keys, original.render_keys);
    assert_eq!(w.page_info().unwrap(), PageInfo::default());
}

#[test]
fn late_preview_ignored_after_apply_at_same_generation() {
    let w = DocWorker::spawn(fixture("small.pdf"), None).unwrap();
    let original = w.render_screen(0, 1., 0).unwrap().rgba;
    let applied = w.set_page_info_at(watermark(), Some(5)).unwrap();
    let pixels = w.render_screen(0, 1., 0).unwrap().rgba;
    let late = w.set_page_info_preview(PageInfo::default(), 5).unwrap();
    assert_eq!(late.render_keys, applied.render_keys);
    assert_eq!(w.render_screen(0, 1., 0).unwrap().rgba, pixels);
    let next = w.set_page_info_preview(PageInfo::default(), 6).unwrap();
    assert_ne!(next.render_keys, applied.render_keys);
    assert_ne!(pixels, original);
    assert_eq!(w.render_screen(0, 1., 0).unwrap().rgba, original);
    assert_eq!(w.page_info().unwrap(), watermark());
}

fn style() -> TextStyle {
    TextStyle {
        font: FontName::Arial,
        size_pt: 24.,
        color: [200, 0, 0],
    }
}

fn numbers(scope: Scope) -> PageInfo {
    PageInfo {
        numbers: Some(pdf_core::PageNumbers {
            format: pdf_core::NumberFormat::OfTotal,
            slot: pdf_core::Slot::BottomRight,
            start: 1,
            style: style(),
            scope,
            keep: Keep::Removable,
        }),
        ..PageInfo::default()
    }
}

fn header(text: &str) -> pdf_core::HeaderFooter {
    pdf_core::HeaderFooter {
        cells: [
            text.to_owned(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
        ],
        style: style(),
        date: "01.12.2026".into(),
        scope: Scope::All,
        keep: Keep::Removable,
    }
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("yadatas-page-info-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn pdf(&self, content: &[u8]) -> PathBuf {
        let mut doc = mupdf::pdf::PdfDocument::new();
        let mut page = doc.new_page((400., 500.)).unwrap();
        page.insert_contents(&mut doc, content, true).unwrap();
        let path = self.0.join("source.pdf");
        doc.save(path.to_str().unwrap()).unwrap();
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn page_info_undo_redo() {
    let w = DocWorker::spawn(fixture("small.pdf"), None).unwrap();
    let expected = watermark();
    let original = w.info();
    w.set_page_info(expected.clone()).unwrap();
    assert!(w.info().can_undo);
    assert_eq!(w.page_info().unwrap(), expected);
    assert_eq!(w.undo().unwrap().unwrap().render_keys, original.render_keys);
    assert_eq!(w.page_info().unwrap(), PageInfo::default());
    assert!(w.redo().unwrap().unwrap().can_undo);
    assert_eq!(w.page_info().unwrap(), expected);
}

#[test]
fn page_numbers_follow_reorder_and_insert() {
    let w = DocWorker::spawn(fixture("mixed.pdf"), None).unwrap();
    let uids = w.info().page_uids;
    let pages = w.pages().unwrap();
    let range = numbers(Scope::Pages(uids.clone()));
    w.set_page_info(range.clone()).unwrap();
    let keys = w.info().render_keys;
    let source = w.add_source(fixture("small.pdf"), None).unwrap();
    let inserted = pdf_core::PageRef {
        source: source.source,
        page: 0,
        rotation: 0,
    };
    let order = vec![pages[1], inserted, pages[0]];
    let reordered = w
        .apply_with_uids(order, vec![Some(uids[1]), None, Some(uids[0])])
        .unwrap();
    assert_eq!(w.page_info().unwrap(), range);
    assert!(!reordered.render_keys[1].contains(":p"));
    assert_ne!(reordered.render_keys[0], keys[1]);
    assert_ne!(reordered.render_keys[2], keys[0]);
    w.set_page_info(numbers(Scope::All)).unwrap();
    assert!(w.info().render_keys.iter().all(|key| key.contains(":p")));
}

#[test]
fn header_footer_tokens_and_turkish() {
    let dir = Scratch::new("header");
    let w = DocWorker::spawn(dir.pdf(b""), None).unwrap();
    let draw = |text| {
        w.set_page_info(PageInfo {
            header_footer: Some(header(text)),
            ..PageInfo::default()
        })
        .unwrap();
        w.render_screen(0, 1., 0).unwrap().rgba
    };
    let pixels = draw("Sayfa {page} / {total} — İğdır Şube");
    assert_eq!(pixels, draw("Sayfa 1 / 1 — İğdır Şube"));
    assert_ne!(pixels, draw("Sayfa 1 / 1 — Igdir Sube"));
    assert_eq!(draw("{date}"), draw("01.12.2026"));
}

#[test]
fn watermark_front_back_render() {
    let dir = Scratch::new("placement");
    let w = DocWorker::spawn(dir.pdf(b"0 g 150 240 100 20 re f"), None).unwrap();
    let original = w.render_screen(0, 1., 0).unwrap();
    let mut info = watermark();
    w.set_page_info(info.clone()).unwrap();
    let front = w.render_screen(0, 1., 0).unwrap();
    assert!(original
        .rgba
        .chunks_exact(4)
        .zip(front.rgba.chunks_exact(4))
        .any(|(before, after)| before[0] == 0 && after[0] > 0));
    info.watermark.as_mut().unwrap().placement = Placement::Back;
    w.set_page_info(info).unwrap();
    let back = w.render_screen(0, 1., 0).unwrap();
    let mut outside_changed = false;
    for (before, after) in original.rgba.chunks_exact(4).zip(back.rgba.chunks_exact(4)) {
        if before[0] == 0 {
            assert_eq!(before, after);
        } else {
            outside_changed |= before != after;
        }
    }
    assert!(outside_changed);
}

#[test]
fn scope_survives_rotate_copy_save_redact_undo() {
    let dir = Scratch::new("identity");
    let w = DocWorker::spawn(fixture("redact_personal.pdf"), None).unwrap();
    let uid = w.info().page_uids[0];
    let scope = Scope::Pages(vec![uid]);
    let mut expected = numbers(scope.clone());
    let mut mark = watermark().watermark.unwrap();
    mark.scope = scope.clone();
    expected.watermark = Some(mark);
    let mut heading = header("Başlık");
    heading.scope = scope;
    expected.header_footer = Some(heading);
    w.set_page_info(expected.clone()).unwrap();

    let original = w.pages().unwrap()[0];
    let rotated = pdf_core::PageRef {
        rotation: 90,
        ..original
    };
    let copied = w
        .apply_with_uids(vec![original, rotated], vec![None, Some(uid)])
        .unwrap();
    assert_ne!(copied.page_uids[0], uid);
    assert_eq!(copied.page_uids[1], uid);
    assert!(!copied.render_keys[0].contains(":p") && copied.render_keys[1].contains(":p"));
    let path = dir.0.join("saved.pdf");
    assert!(matches!(
        w.save(pdf_core::SaveTarget::As(path.clone())).unwrap(),
        pdf_core::SaveOutcome::Reopened(_)
    ));
    assert_eq!(w.info().page_uids, copied.page_uids);
    assert_eq!(w.page_info().unwrap(), expected);
    let reopened = w.info();
    assert_eq!(reopened.render_keys[0], reopened.keys[0]);
    assert!(!reopened.render_keys[0].contains(":p") && reopened.render_keys[1].contains(":p"));
    let saved = DocWorker::spawn(path, None).unwrap();
    let mut persisted = expected.clone();
    let output_scope = Scope::Pages(vec![saved.info().page_uids[1]]);
    persisted.watermark.as_mut().unwrap().scope = output_scope.clone();
    persisted.numbers.as_mut().unwrap().scope = output_scope.clone();
    persisted.header_footer.as_mut().unwrap().scope = output_scope;
    assert_eq!(saved.page_info().unwrap(), persisted);
    drop(saved);

    let rect = pdf_core::RectPt {
        x: 0.,
        y: 0.,
        w: 100.,
        h: 100.,
    };
    w.apply_draft(pdf_core::DraftOp::Add(vec![(
        0,
        rect,
        pdf_core::Fill::White,
    )]))
    .unwrap();
    w.erase().unwrap();
    assert_eq!(w.info().page_uids, copied.page_uids);
    assert_eq!(w.page_info().unwrap(), expected);
    assert_eq!(w.undo().unwrap().unwrap().page_uids, copied.page_uids);
    assert_eq!(w.page_info().unwrap(), expected);

    let pages = w.pages().unwrap();
    let deleted = w
        .apply_with_uids(vec![pages[0]], vec![Some(copied.page_uids[0])])
        .unwrap();
    assert!(!deleted.render_keys[0].contains(":p"));
    assert_eq!(w.page_info().unwrap(), PageInfo::default());
    assert_eq!(w.undo().unwrap().unwrap().page_uids, copied.page_uids);
    assert_eq!(w.page_info().unwrap(), expected);
}

#[test]
fn print_reads_applied_not_preview() {
    let w = DocWorker::spawn(fixture("small.pdf"), None).unwrap();
    w.set_page_info(watermark()).unwrap();
    let applied = w.render(0, 1., u64::MAX).unwrap();
    w.set_page_info_preview(PageInfo::default(), 1).unwrap();
    let screen = w.render_screen(0, 1., 0).unwrap();
    assert_ne!(screen.rgba, applied.rgba);
    assert_eq!(
        w.render_thumbnail(0, 1., u64::MAX).unwrap().rgba,
        screen.rgba
    );
    assert_eq!(w.render(0, 1., u64::MAX).unwrap().rgba, applied.rgba);
    assert!(w.info().can_undo);
    w.set_page_info_at(watermark(), Some(3)).unwrap();
    let keys = w.info().render_keys;
    w.set_page_info_preview(PageInfo::default(), 2).unwrap();
    assert_eq!(w.info().render_keys, keys);
}

#[test]
fn cache_key_changes_with_numbering() {
    let w = DocWorker::spawn(fixture("mixed.pdf"), None).unwrap();
    let refs = w.pages().unwrap();
    let uids = w.info().page_uids;
    let original = w.set_page_info(numbers(Scope::All)).unwrap().render_keys;
    let expanded = w
        .apply_with_uids(
            vec![refs[0], refs[1], refs[1]],
            vec![Some(uids[0]), Some(uids[1]), None],
        )
        .unwrap();
    assert_ne!(expanded.render_keys[0], original[0]);
    assert_ne!(expanded.render_keys[1], original[1]);
    assert_ne!(expanded.render_keys[1], expanded.render_keys[2]);
    let pixels = w.render_thumbnail(1, 1., u64::MAX).unwrap().rgba;
    assert_ne!(pixels, w.render_thumbnail(2, 1., u64::MAX).unwrap().rgba);
}

#[test]
fn cache_key_changes_with_style_and_text() {
    let w = DocWorker::spawn(fixture("small.pdf"), None).unwrap();
    let mut info = numbers(Scope::All);
    let original = w.set_page_info(info.clone()).unwrap();
    let n = info.numbers.as_mut().unwrap();
    n.style.color = [0, 80, 200];
    n.format = pdf_core::NumberFormat::Word {
        word: "Sayfa".into(),
    };
    let changed = w.set_page_info(info).unwrap();
    assert_ne!(original.render_keys, changed.render_keys);
}

#[test]
fn invalid_page_info_rejected() {
    let w = DocWorker::spawn(fixture("small.pdf"), None).unwrap();
    let baseline = w.info().render_keys;
    let invalid = |info| {
        assert_eq!(
            w.set_page_info(info).unwrap_err(),
            pdf_core::CoreError::PageInfoInvalid
        )
    };
    invalid(numbers(Scope::Pages(vec![pdf_core::PageUid(u64::MAX)])));
    invalid(numbers(Scope::Pages(vec![])));
    let uid = w.info().page_uids[0];
    let mixed = DocWorker::spawn(fixture("mixed.pdf"), None).unwrap();
    let mixed_uid = mixed.info().page_uids[0];
    assert_eq!(
        mixed
            .set_page_info(numbers(Scope::Pages(vec![mixed_uid; 2])))
            .unwrap_err(),
        pdf_core::CoreError::PageInfoInvalid
    );
    invalid(numbers(Scope::Pages(vec![
        uid;
        w.info().page_count as usize + 1
    ])));
    let mut info = numbers(Scope::All);
    info.numbers.as_mut().unwrap().format = pdf_core::NumberFormat::Word {
        word: "ş".repeat(33),
    };
    invalid(info);
    let mut h = header("{date}");
    h.date = "ş".repeat(65);
    invalid(PageInfo {
        header_footer: Some(h),
        ..PageInfo::default()
    });
    let mut h = header(&"{date}".repeat(32));
    h.date = "ş".repeat(64);
    invalid(PageInfo {
        header_footer: Some(h),
        ..PageInfo::default()
    });
    let mut info = numbers(Scope::All);
    info.numbers.as_mut().unwrap().start = 1_000_000;
    invalid(info);
    let mut info = watermark();
    info.watermark.as_mut().unwrap().anchor = Anchor::Grid(9);
    invalid(info);
    let mut info = watermark();
    if let WatermarkContent::Text { text, .. } = &mut info.watermark.as_mut().unwrap().content {
        *text = "ş".repeat(2_001);
    }
    invalid(info);
    let mut info = watermark();
    let WatermarkContent::Text { opacity, .. } = &mut info.watermark.as_mut().unwrap().content
    else {
        unreachable!()
    };
    *opacity = f32::NAN;
    invalid(info);
    let mut info = watermark();
    info.watermark.as_mut().unwrap().content = WatermarkContent::Image {
        image: pdf_core::ImageId(200),
        scale: 1.,
        opacity: 1.,
    };
    invalid(info);
    assert_eq!(w.info().render_keys, baseline);
    assert!(!w.info().can_undo);

    let mut info = numbers(Scope::All);
    info.numbers.as_mut().unwrap().format = pdf_core::NumberFormat::Word {
        word: "ş".repeat(32),
    };
    let mut h = header(&format!("{}{}", "{date}".repeat(31), "ş".repeat(16)));
    h.date = "ş".repeat(64);
    info.header_footer = Some(h);
    w.set_page_info(info).unwrap();
}

#[test]
fn blank_header_footer_is_removed_on_apply() {
    let w = DocWorker::spawn(fixture("small.pdf"), None).unwrap();
    let initial = w.info();
    w.set_page_info(PageInfo {
        header_footer: Some(header("Başlık")),
        ..PageInfo::default()
    })
    .unwrap();
    let cleared = w
        .set_page_info(PageInfo {
            header_footer: Some(header(" \t\n ")),
            ..PageInfo::default()
        })
        .unwrap();
    assert_eq!(w.page_info().unwrap(), PageInfo::default());
    assert_eq!(cleared.render_keys, initial.render_keys);
}

#[test]
fn blank_header_footer_is_removed_on_preview() {
    let w = DocWorker::spawn(fixture("small.pdf"), None).unwrap();
    let initial = w.info();
    let mut blank = header(" \t\n ");
    blank.scope = Scope::Pages(vec![]);
    let preview = w
        .set_page_info_preview(
            PageInfo {
                header_footer: Some(blank),
                ..PageInfo::default()
            },
            1,
        )
        .unwrap();
    assert_eq!(preview.render_keys, initial.render_keys);
}

#[test]
fn numbers_and_header_slot_exclusive() {
    let w = DocWorker::spawn(fixture("small.pdf"), None).unwrap();
    let mut info = numbers(Scope::All);
    info.numbers.as_mut().unwrap().slot = pdf_core::Slot::TopLeft;
    info.header_footer = Some(header("Başlık"));
    assert_eq!(
        w.set_page_info(info).unwrap_err(),
        pdf_core::CoreError::PageInfoSlotConflict
    );
    assert!(!w.info().can_undo);
}

#[test]
fn blank_header_cell_does_not_conflict_with_numbers() {
    let w = DocWorker::spawn(fixture("small.pdf"), None).unwrap();
    let mut info = numbers(Scope::All);
    let mut heading = header("Başlık");
    heading.cells[5] = " ".into();
    info.header_footer = Some(heading);
    w.set_page_info_preview(info.clone(), 1).unwrap();
    w.set_page_info(info).unwrap();
}

#[test]
fn page_only_with_info_uses_marked_list() {
    let w = DocWorker::spawn(fixture("small.pdf"), None).unwrap();
    let original = w.render_screen(0, 1., 0).unwrap();
    w.set_page_info(numbers(Scope::All)).unwrap();
    assert!(!w.info().has_marks);
    assert_ne!(w.render_screen(0, 1., 0).unwrap().rgba, original.rgba);
}

#[test]
fn watermark_images_survive_preview_apply_and_history() {
    let w = DocWorker::spawn(fixture("small.pdf"), None).unwrap();
    let png = include_bytes!("golden/small-p1-x1.png").to_vec();
    let (id, _) = w.add_image(png.clone()).unwrap();
    let mut info = watermark();
    info.watermark.as_mut().unwrap().content = WatermarkContent::Image {
        image: id,
        scale: 0.15,
        opacity: 1.,
    };
    let blank_screen = w.render_screen(0, 1., 0).unwrap();
    w.set_page_info_preview(info.clone(), 1).unwrap();
    let preview = w.render_screen(0, 1., 0).unwrap().rgba;
    let blank_print = w.render(0, 1., 0).unwrap();
    let blank_print = blank_print.rgba;
    assert_ne!(preview, blank_print);
    w.add_image(png.clone()).unwrap();
    w.set_page_info_at(info, Some(2)).unwrap();
    assert_eq!(w.render_screen(0, 1., 0).unwrap().rgba, preview);
    let printed = w.render(0, 1., 0).unwrap();
    assert_eq!((printed.width, printed.height), (blank_screen.width, blank_screen.height));
    let print = printed.rgba;
    assert_ne!(print, blank_print);
    // Screen and print differ in resampling, so compare where the watermark landed (bounding box of changed pixels), not bytes.
    let changed = |after: &[u8], before: &[u8]| {
        let (mut x0, mut y0, mut x1, mut y1, mut n) = (u32::MAX, u32::MAX, 0, 0, 0u32);
        for (i, (a, b)) in after.chunks_exact(4).zip(before.chunks_exact(4)).enumerate() {
            if a == b { continue; }
            let (x, y) = (i as u32 % blank_screen.width, i as u32 / blank_screen.width);
            (x0, y0, x1, y1, n) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y), n + 1);
        }
        (x0, y0, x1, y1, n)
    };
    let screen_box = changed(&preview, &blank_screen.rgba);
    let print_box = changed(&print, &blank_print);
    assert!(screen_box.4 > 100 && print_box.4 > 100, "watermark must visibly change both outputs");
    for (s, p) in [screen_box.0, screen_box.1, screen_box.2, screen_box.3].into_iter().zip([print_box.0, print_box.1, print_box.2, print_box.3]) {
        assert!(s.abs_diff(p) <= 2, "screen {screen_box:?} and print {print_box:?} must place the watermark alike");
    }
    w.set_page_info(PageInfo::default()).unwrap();
    w.add_image(png).unwrap();
    w.undo().unwrap().unwrap();
    assert_eq!(w.render_screen(0, 1., 0).unwrap().rgba, preview);
    assert_eq!(w.render(0, 1., 0).unwrap().rgba, print);
    let mut diagonal = w.page_info().unwrap();
    diagonal.watermark.as_mut().unwrap().anchor = Anchor::Diagonal;
    w.set_page_info(diagonal).unwrap();
    assert_ne!(w.render_screen(0, 1., 0).unwrap().rgba, preview);
    assert_ne!(w.render(0, 1., 0).unwrap().rgba, print);
}
