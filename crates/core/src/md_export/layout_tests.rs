use super::layout::{assemble, split_lines, VectorRect};
use super::model::{Block, Line, Span};

fn line(x0: f32, y0: f32, text: &str) -> Line {
    let w = text.chars().count() as f32 * 5.;
    Line { spans: vec![Span { text: text.into(), size: 10., bold: false, italic: false, link: None, mono: false, strike: false }], bbox: [x0, y0, x0 + w, y0 + 10.], block_break: false }
}

fn text(lines: Vec<Line>) -> Block {
    let bbox = lines.iter().fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |b, l| [b[0].min(l.bbox[0]), b[1].min(l.bbox[1]), b[2].max(l.bbox[2]), b[3].max(l.bbox[3])]);
    Block::Text { lines, bbox, quote: false }
}

fn stroke(bbox: [f32; 4]) -> VectorRect {
    VectorRect { bbox, stroked: true }
}

fn rects(list: &[[f32; 4]]) -> Vec<VectorRect> {
    list.iter().map(|b| stroke(*b)).collect()
}

/// Hücre başına çizilen bitişik kenarlık parçaları tek çizgi olur; kalın dolgu dikdörtgenler ve çizgi olmayanlar sayılmaz.
#[test]
fn per_cell_border_segments_merge_into_one_line() {
    let mut vectors = rects(&[[64., 100., 200., 101.], [200., 100., 300., 101.], [300., 100.5, 400., 101.5], [64., 300., 66., 340.]]);
    vectors.push(VectorRect { bbox: [10., 200., 500., 260.], stroked: false });
    let lines = split_lines(&vectors);
    assert_eq!(lines.h.len(), 1);
    assert_eq!((lines.h[0].x0, lines.h[0].x1), (64., 400.));
    assert_eq!(lines.v.len(), 1);
}

/// Çizgiyle çizilmiş dikdörtgen (`re S`) dört kenar çizgisine ayrılır.
#[test]
fn stroked_rectangle_gives_four_edges() {
    let lines = split_lines(&rects(&[[100., 100., 300., 140.]]));
    assert_eq!((lines.h.len(), lines.v.len()), (2, 2));
}

/// Tablonun üstündeki ayraç çizgi tabloya katılmaz (büyük boşluk), tablo satırları katılır.
#[test]
fn separator_far_above_the_table_stays_a_rule() {
    // Ayraç y=50; tablo çizgileri y=120, 140, 160, 180 (aynı genişlik); satır başına iki hücre. Ayracın altında ve üstünde içerik var.
    let lines = split_lines(&rects(&[[50., 50., 500., 51.], [50., 120., 500., 121.], [50., 140., 500., 141.], [50., 160., 500., 161.], [50., 180., 500., 181.]]));
    let mut blocks: Vec<Block> = vec![text(vec![line(60., 20., "ust")]), text(vec![line(60., 70., "orta")])];
    blocks.extend([("Ad", "Sayi", 125.), ("Ali", "30", 145.), ("Veli", "41", 165.)].iter().map(|(a, b, y)| text(vec![line(60., *y, a), line(300., *y, b)])));
    let out = assemble(blocks, &lines, 595.);
    assert_eq!(out.iter().filter(|b| matches!(b, Block::Table { .. })).count(), 1, "{out:#?}");
    assert_eq!(out.iter().filter(|b| matches!(b, Block::Rule { .. })).count(), 1, "{out:#?}");
    let Some(Block::Table { rows, .. }) = out.iter().find(|b| matches!(b, Block::Table { .. })) else { unreachable!() };
    assert_eq!(rows, &vec![vec!["Ad".to_owned(), "Sayi".into()], vec!["Ali".into(), "30".into()], vec!["Veli".into(), "41".into()]]);
}

/// Yazının üstünden geçen uzun çizgi ayraç değildir; satır içi kod parçası aynı satırda birleşir.
#[test]
fn line_through_text_is_not_a_rule_and_same_baseline_pieces_join() {
    let lines = split_lines(&rects(&[[50., 105., 520., 106.]]));
    let blocks = vec![text(vec![line(60., 100., "metin"), line(95., 100., "devam")])];
    let out = assemble(blocks, &lines, 595.);
    assert!(!out.iter().any(|b| matches!(b, Block::Rule { .. })));
    let Some(Block::Text { lines, .. }) = out.first() else { panic!("{out:#?}") };
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].spans.iter().map(|s| s.text.as_str()).collect::<String>(), "metin devam");
}

/// Dört kenarlı çerçeve (dört ayrı çizgi ya da dikdörtgen) ne alıntı ne ayraçtır.
#[test]
fn four_sided_frame_is_neither_quote_nor_rule() {
    let strokes = [[60., 100., 400., 101.], [60., 160., 400., 161.], [60., 100., 61., 161.], [400., 100., 401., 161.]];
    for frame in [rects(&strokes), rects(&[[60., 100., 401., 161.]])] {
        let lines = split_lines(&frame);
        let blocks = vec![text(vec![line(30., 40., "ustte")]), text(vec![line(70., 115., "cerceve ici yazi")]), text(vec![line(30., 190., "altta")])];
        let out = assemble(blocks, &lines, 595.);
        assert!(!out.iter().any(|b| matches!(b, Block::Rule { .. })), "{out:#?}");
        assert!(out.iter().all(|b| !matches!(b, Block::Text { quote: true, .. })), "{out:#?}");
    }
}

/// Yatay çizgi yalnız iki içerik bloğunun arasındaysa ayraçtır; ilk bloktan önce ya da son bloktan sonra değil.
#[test]
fn rule_only_between_two_content_blocks() {
    let lines = split_lines(&rects(&[[50., 30., 500., 31.], [50., 100., 500., 101.], [50., 400., 500., 401.]]));
    let blocks = vec![text(vec![line(60., 60., "birinci")]), text(vec![line(60., 140., "ikinci")])];
    let out = assemble(blocks, &lines, 595.);
    assert_eq!(out.iter().filter(|b| matches!(b, Block::Rule { .. })).count(), 1, "{out:#?}");
    assert!(matches!(out[1], Block::Rule { .. }), "{out:#?}");
}

/// Senkron iki sütunlu kısa düzyazı (sayı/tarih sütunu yok) tablo olmaz; sayı sütunu olan iki sütunlu liste tablo olur.
#[test]
fn borderless_two_column_prose_is_not_a_table_but_a_numeric_one_is() {
    let rows = |data: &[(&str, &str)]| -> Vec<Block> { data.iter().enumerate().map(|(i, (a, b))| text(vec![line(60., 100. + 14. * i as f32, a), line(300., 100. + 14. * i as f32, b)])).collect() };
    let prose = assemble(rows(&[("Kisa bir cumle", "Baska bir cumle"), ("Ikinci satir burada", "Ikinci satir orada"), ("Ucuncu satir burada", "Ucuncu satir orada")]), &split_lines(&[]), 595.);
    assert!(!prose.iter().any(|b| matches!(b, Block::Table { .. })), "{prose:#?}");
    let numeric = assemble(rows(&[("Urun", "Fiyat"), ("Elma", "12 TL"), ("Armut", "7 TL"), ("Muz", "30 TL")]), &split_lines(&[]), 595.);
    assert!(numeric.iter().any(|b| matches!(b, Block::Table { .. })), "{numeric:#?}");
}

/// Çizgili tabloda üst çizgiyi aşan başlık satırı hücreye girmez (orta noktası içeride olsa da).
#[test]
fn heading_overlapping_the_top_rule_is_not_a_cell() {
    let lines = split_lines(&rects(&[[50., 120., 500., 121.], [50., 140., 500., 141.], [50., 160., 500., 161.]]));
    let mut heading = line(60., 112., "Baslik tabloya yakin");
    heading.bbox[3] = 130.;
    let blocks = vec![text(vec![heading]), text(vec![line(60., 125., "Ad"), line(300., 125., "Sayi")]), text(vec![line(60., 145., "Ali"), line(300., 145., "30")])];
    let out = assemble(blocks, &lines, 595.);
    let Some(Block::Table { rows, .. }) = out.iter().find(|b| matches!(b, Block::Table { .. })) else { panic!("{out:#?}") };
    assert_eq!(rows[0], ["Ad", "Sayi"]);
    assert!(out.iter().any(|b| matches!(b, Block::Text { lines, .. } if line_text_of(&lines[0]) == "Baslik tabloya yakin")), "{out:#?}");
}

fn line_text_of(l: &Line) -> String {
    l.spans.iter().map(|s| s.text.as_str()).collect()
}
