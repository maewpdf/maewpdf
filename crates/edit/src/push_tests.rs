//! Thai edition: the content below a paragraph follows it when a rewrite makes it taller or
//! shorter ([`crate::text::follow_paragraph`]).

use pdfcraft_cos::{Dict, Document, Object, Stream};

use crate::text::{self, BlockStyle, Followed};

/// A 400 × 600 page drawing `content` with Helvetica as `/F1`, and `annots` on it.
fn page(content: &str, annots: Vec<Object>) -> Document {
    let mut doc = Document::new_empty();
    let pages = doc.add(Object::Null);
    let font: Dict = [
        (b"Type".to_vec(), Object::Name(b"Font".to_vec())),
        (b"Subtype".to_vec(), Object::Name(b"Type1".to_vec())),
        (b"BaseFont".to_vec(), Object::Name(b"Helvetica".to_vec())),
        (b"Encoding".to_vec(), Object::Name(b"WinAnsiEncoding".to_vec())),
    ]
    .into_iter()
    .collect();
    let fonts: Dict = [(b"F1".to_vec(), Object::Dict(font))].into_iter().collect();
    let resources: Dict = [(b"Font".to_vec(), Object::Dict(fonts))].into_iter().collect();
    let contents = doc.add(Stream::flate(Dict::new(), content.as_bytes()));
    let mut page: Dict = [
        (b"Type".to_vec(), Object::Name(b"Page".to_vec())),
        (b"Parent".to_vec(), Object::Ref(pages)),
        (b"MediaBox".to_vec(), Object::Array([0, 0, 400, 600].map(Object::from).to_vec())),
        (b"Contents".to_vec(), Object::Ref(contents)),
        (b"Resources".to_vec(), Object::Dict(resources)),
    ]
    .into_iter()
    .collect();
    if !annots.is_empty() {
        page.set(b"Annots".to_vec(), Object::Array(annots));
    }
    let page = doc.add(page);
    let tree: Dict = [
        (b"Type".to_vec(), Object::Name(b"Pages".to_vec())),
        (b"Kids".to_vec(), Object::Array(vec![Object::Ref(page)])),
        (b"Count".to_vec(), Object::Int(1)),
    ]
    .into_iter()
    .collect();
    doc.set(pages, Object::Dict(tree));
    let catalog: Dict = [(b"Type".to_vec(), Object::Name(b"Catalog".to_vec())), (b"Pages".to_vec(), Object::Ref(pages))].into_iter().collect();
    let catalog = doc.add(catalog);
    doc.trailer_mut().set(b"Root".to_vec(), Object::Ref(catalog));
    doc
}

/// A paragraph of one row at `(x, y)`, in its own `/P` region.
fn row(x: f64, y: f64, text: &str) -> String {
    format!("/P BMC BT /F1 12 Tf {x} {y} Td ({text}) Tj ET EMC\n")
}

const SHORT: &str = "Alpha beta gamma";
const LONG: &str = "Alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu";

/// Page 0's content, its streams decoded and joined.
fn page_content(doc: &Document) -> Vec<u8> {
    let p = pdfcraft_model::pages(doc).swap_remove(0);
    let c = p.dict.get(b"Contents").unwrap();
    match &*doc.resolve(c) {
        Object::Stream(s) => s.decoded().unwrap(),
        Object::Array(a) => a
            .iter()
            .flat_map(|x| match &*doc.resolve(x) {
                Object::Stream(s) => s.decoded().unwrap(),
                _ => Vec::new(),
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// The baseline of the line that starts with `start`.
fn baseline(doc: &Document, start: &str) -> f64 {
    let lines = text::text_lines(doc, 0).unwrap();
    let line = lines.iter().find(|l| l.text.starts_with(start)).unwrap_or_else(|| panic!("no line {start:?}: {:?}", texts(doc)));
    line.origin_baseline()
}

fn texts(doc: &Document) -> Vec<String> {
    text::text_lines(doc, 0).unwrap().iter().map(|l| l.text.clone()).collect()
}

/// The index of the paragraph that starts with `start`.
fn block(doc: &Document, start: &str) -> usize {
    text::text_blocks(doc, 0).unwrap().iter().position(|b| b.text.starts_with(start)).unwrap()
}

/// Rewrite the paragraph starting with "Alpha" as `text` wrapped at 120 points, the content below
/// following it.
fn rewrite(doc: &mut Document, text_: &str) -> Followed {
    let index = block(doc, "Alpha");
    let end = text::paragraph_end(doc, 0, index).unwrap();
    text::rewrite_block(doc, 0, index, Some(text_), &BlockStyle { width: Some(120.0), ..Default::default() }).unwrap();
    text::follow_paragraph(doc, &end).unwrap()
}

fn rows_of(doc: &Document, start: &str) -> usize {
    text::text_blocks(doc, 0).unwrap().iter().find(|b| b.text.starts_with(start)).map_or(0, |b| b.rows.len())
}

/// A paragraph rewritten taller pushes the one below it down by as much as it grew; a paragraph
/// beside it, in another column, stays. Rewritten short again, the one below comes back exactly.
#[test]
fn a_taller_paragraph_pushes_the_one_below_and_brings_it_back_when_shorter() {
    let content = [row(40.0, 500.0, SHORT), row(40.0, 470.0, "Second paragraph"), row(260.0, 470.0, "Beside it")].concat();
    let mut doc = page(&content, Vec::new());
    let (second, beside) = (baseline(&doc, "Second"), baseline(&doc, "Beside"));
    let last = |doc: &Document| {
        let lines = text::text_lines(doc, 0).unwrap();
        let b = text::text_blocks(doc, 0).unwrap().into_iter().find(|b| b.text.starts_with("Alpha")).unwrap();
        b.rows.last().unwrap().iter().map(|i| lines[*i].origin_baseline()).fold(f64::INFINITY, f64::min)
    };
    let before = last(&doc);
    let followed = rewrite(&mut doc, LONG);
    assert!(rows_of(&doc, "Alpha") > 1, "{:?}", texts(&doc));
    let grew = before - last(&doc);
    assert_eq!(followed, Followed::Pushed(grew), "{:?}", texts(&doc));
    assert!((baseline(&doc, "Second") - (second - grew)).abs() < 0.01, "pushed by {grew}: {}", baseline(&doc, "Second"));
    assert!((baseline(&doc, "Beside") - beside).abs() < 0.01, "the column beside stays");

    let followed = rewrite(&mut doc, SHORT);
    assert_eq!(followed, Followed::Pulled(grew));
    assert!((baseline(&doc, "Second") - second).abs() < 0.01, "back where it was: {}", baseline(&doc, "Second"));
    assert!((baseline(&doc, "Beside") - beside).abs() < 0.01);
    let page = pdfcraft_model::pages(&doc).remove(0);
    assert!(page.dict.get(text::PUSHED_KEY).is_none(), "nothing left to remember");
}

/// A paragraph that never pushed anything leaves the content below where it is when it gets
/// shorter: its author put it there.
#[test]
fn a_paragraph_that_pushed_nothing_pulls_nothing_up_when_shorter() {
    let content = [row(40.0, 500.0, SHORT), row(40.0, 400.0, "Second paragraph")].concat();
    let mut doc = page(&content, Vec::new());
    let index = block(&doc, "Alpha");
    text::rewrite_block(&mut doc, 0, index, Some(LONG), &BlockStyle { width: Some(120.0), ..Default::default() }).unwrap();
    let second = baseline(&doc, "Second");
    assert_eq!(rewrite(&mut doc, SHORT), Followed::Still);
    assert!((baseline(&doc, "Second") - second).abs() < 0.01);
}

/// A rule drawn below can't move: what lies between the paragraph and it is pushed when there is
/// room above it, and what lies under it stays.
#[test]
fn a_push_stops_above_a_rule_and_leaves_what_is_under_it() {
    let content =
        [row(40.0, 500.0, SHORT), row(40.0, 470.0, "Second paragraph"), "40 300 m 360 300 l S\n".into(), row(40.0, 280.0, "Under the rule")].concat();
    let mut doc = page(&content, Vec::new());
    let (second, under) = (baseline(&doc, "Second"), baseline(&doc, "Under"));
    let Followed::Pushed(grew) = rewrite(&mut doc, LONG) else { panic!("{:?}", texts(&doc)) };
    assert!((baseline(&doc, "Second") - (second - grew)).abs() < 0.01);
    assert!((baseline(&doc, "Under") - under).abs() < 0.01, "under the rule stays");
}

/// With no room above the rule (or a field) for what lies between, nothing moves, and the edit
/// says so; the text edit itself stays.
#[test]
fn a_push_with_no_room_above_a_rule_or_a_field_moves_nothing() {
    let rule = [row(40.0, 500.0, SHORT), row(40.0, 470.0, "Second paragraph"), "40 462 m 360 462 l S\n".into()].concat();
    let field = |doc: &mut Document| {
        let d: Dict = [
            (b"Type".to_vec(), Object::Name(b"Annot".to_vec())),
            (b"Subtype".to_vec(), Object::Name(b"Widget".to_vec())),
            (b"Rect".to_vec(), Object::Array([40, 440, 200, 462].map(Object::from).to_vec())),
        ]
        .into_iter()
        .collect();
        Object::Ref(doc.add(d))
    };
    let mut ruled = page(&rule, Vec::new());
    let mut with_field = page(&[row(40.0, 500.0, SHORT), row(40.0, 470.0, "Second paragraph")].concat(), Vec::new());
    let annot = field(&mut with_field);
    let p = pdfcraft_model::pages(&with_field).remove(0);
    with_field.update_dict(p.obj, |d| d.set(b"Annots".to_vec(), Object::Array(vec![annot]))).unwrap();
    for doc in [&mut ruled, &mut with_field] {
        let second = baseline(doc, "Second");
        assert_eq!(rewrite(doc, LONG), Followed::Blocked, "{:?}", texts(doc));
        assert!(rows_of(doc, "Alpha") > 1, "the text edit stays");
        assert!((baseline(doc, "Second") - second).abs() < 0.01, "nothing moved");
    }
}

/// Content near the bottom of the page has no room to go down: nothing moves.
#[test]
fn a_push_past_the_bottom_of_the_page_moves_nothing() {
    let content = [row(40.0, 40.0, SHORT), row(40.0, 10.0, "Second paragraph")].concat();
    let mut doc = page(&content, Vec::new());
    let second = baseline(&doc, "Second");
    assert_eq!(rewrite(&mut doc, LONG), Followed::Blocked);
    assert!((baseline(&doc, "Second") - second).abs() < 0.01);
}

/// Pushed and pulled back many times, the page's content stays about as long as it was.
#[test]
fn pushing_and_pulling_back_again_and_again_does_not_grow_the_content() {
    let content = [row(40.0, 500.0, SHORT), row(40.0, 470.0, "Second paragraph"), row(40.0, 440.0, "Third paragraph")].concat();
    let mut doc = page(&content, Vec::new());
    let second = baseline(&doc, "Second");
    // Its operators and operands, not the blank lines between them.
    let size = |doc: &Document| String::from_utf8_lossy(&page_content(doc)).split_whitespace().count();
    rewrite(&mut doc, LONG);
    rewrite(&mut doc, SHORT);
    let first = size(&doc);
    for _ in 0..20 {
        let pushed = rewrite(&mut doc, LONG);
        assert!(matches!(pushed, Followed::Pushed(_)), "{pushed:?} {:?} {:?}", texts(&doc), String::from_utf8_lossy(&page_content(&doc)));
        let pulled = rewrite(&mut doc, SHORT);
        assert!(matches!(pulled, Followed::Pulled(_)), "{pulled:?} {:?}", texts(&doc));
    }
    assert!((baseline(&doc, "Second") - second).abs() < 0.01);
    assert_eq!(size(&doc), first, "{}", String::from_utf8_lossy(&page_content(&doc)));
}

/// A box its text grew taller shrinks with its text again: its height was read as the box's (never
/// smaller than its text) and written back as the height it was given, so it stayed as tall.
#[test]
fn a_box_grown_by_its_text_shrinks_with_it_again() {
    let mut doc = page(&row(40.0, 500.0, SHORT), Vec::new());
    let width = BlockStyle { width: Some(120.0), ..Default::default() };
    let height = |doc: &Document| text::text_blocks(doc, 0).unwrap()[0].frame.map(|f| f[3] - f[1]).unwrap_or(0.0);
    text::rewrite_block(&mut doc, 0, 0, Some(LONG), &width).unwrap();
    let tall = height(&doc);
    text::rewrite_block(&mut doc, 0, 0, Some(SHORT), &width).unwrap();
    let block = text::text_blocks(&doc, 0).unwrap().remove(0);
    assert!(height(&doc) < tall / 2.0, "{tall} then {}", height(&doc));
    assert!((height(&doc) - (block.rect[3] - block.rect[1])).abs() < 0.01, "as tall as its one row");
    // A height it was given stays.
    text::rewrite_block(&mut doc, 0, 0, Some(SHORT), &BlockStyle { height: Some(80.0), ..width.clone() }).unwrap();
    text::rewrite_block(&mut doc, 0, 0, Some(LONG), &width).unwrap();
    text::rewrite_block(&mut doc, 0, 0, Some(SHORT), &width).unwrap();
    assert!((height(&doc) - 80.0).abs() < 0.01, "{}", height(&doc));
}

/// Text moved down and up again and again keeps the same operators: each move set its rise round
/// the text again, and left the last move's in place.
#[test]
fn text_moved_again_and_again_keeps_its_operators() {
    let mut doc = page(&[row(40.0, 470.0, "Second paragraph"), row(40.0, 440.0, "Third paragraph")].concat(), Vec::new());
    let size = |doc: &Document| String::from_utf8_lossy(&page_content(doc)).split_whitespace().count();
    let targets: Vec<_> = crate::objects::editable_objects(&doc, 0).unwrap().into_iter().map(|o| o.target).collect();
    crate::objects::move_objects(&mut doc, 0, &targets, [0.0, -20.0]).unwrap();
    let first = size(&doc);
    for _ in 0..10 {
        crate::objects::move_objects(&mut doc, 0, &targets, [0.0, 20.0]).unwrap();
        crate::objects::move_objects(&mut doc, 0, &targets, [0.0, -20.0]).unwrap();
    }
    assert_eq!(size(&doc), first, "{}", String::from_utf8_lossy(&page_content(&doc)));
    assert!((baseline(&doc, "Second") - 450.0).abs() < 0.01);
    assert!((baseline(&doc, "Third") - 420.0).abs() < 0.01);
}

/// Text growing inside a box taller than it pushes nothing; past the box's bottom, it pushes by as
/// much as it reaches past it, and back inside it, that comes back up.
#[test]
fn a_paragraph_growing_inside_its_box_pushes_only_past_it() {
    let content = [row(40.0, 500.0, SHORT), row(40.0, 400.0, "Second paragraph")].concat();
    let mut doc = page(&content, Vec::new());
    // A box 50 points tall: room for three rows, not four.
    text::rewrite_block(&mut doc, 0, 0, Some(SHORT), &BlockStyle { width: Some(120.0), height: Some(50.0), ..Default::default() }).unwrap();
    let second = baseline(&doc, "Second");
    let three = "Alpha beta gamma delta epsilon zeta eta theta iota";
    assert_eq!(rewrite(&mut doc, three), Followed::Still, "{:?}", texts(&doc));
    assert!((baseline(&doc, "Second") - second).abs() < 0.01);
    let Followed::Pushed(past) = rewrite(&mut doc, LONG) else { panic!("{:?}", texts(&doc)) };
    assert!(past > 0.0 && past < 14.4, "only what reaches past the box: {past}");
    assert_eq!(rewrite(&mut doc, SHORT), Followed::Pulled(past));
    assert!((baseline(&doc, "Second") - second).abs() < 0.01);
}

/// Thai edition: a justified paragraph whose first row keeps few words stretches its gaps as wide
/// as its box needs, and a font with no space glyph draws each gap as a move alone. A gap wider
/// than a word space and a half split that row into paragraphs read apart, so the row wrapped
/// below stood alone too, and the next edit wrote them over each other. Text far apart in no box,
/// or in two boxes of the same size, is still apart.
#[test]
fn a_justified_row_with_wide_gaps_stays_one_paragraph() {
    let rows = |a: &str, b: &str| {
        format!("{a}BT /F1 12 Tf 40 500 Td (Alpha) Tj ET {b}BT /F1 12 Tf 200 500 Td (beta) Tj ET BT /F1 12 Tf 40 486 Td (gamma) Tj ET EMC\n")
    };
    let boxed = "/PCBox <</W 300 /A 3>> BDC ";
    let read = |content: &str| {
        let doc = page(content, Vec::new());
        text::text_blocks(&doc, 0).unwrap().iter().map(|b| (b.text.clone(), b.rows.len())).collect::<Vec<_>>()
    };
    let one = read(&rows(boxed, ""));
    assert_eq!(one.len(), 1, "one paragraph: {one:?}");
    assert_eq!(one[0].1, 2, "{one:?}");
    // Apart: in no box, and in two boxes the same size.
    assert!(read(&rows("/P BMC ", "")).len() > 1);
    assert!(read(&rows(boxed, &format!("EMC {boxed}"))).len() > 1);
}
