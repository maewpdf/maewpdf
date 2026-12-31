use super::*;
use crate::tests::part;
use crate::{Block, Shape};

fn block(text: &str, x: f64, y: f64) -> Block {
    Block {
        text: text.into(),
        rect: [x, y, x + 40.0, y + 12.0],
        size: 12.0,
        bold: false,
        italic: false,
        color: [0.0; 3],
        rotation: 0.0,
        space_around: [false; 2],
        font: "ABCDEF+THSarabunNew-Bold".into(),
        bullet: false,
        indent: 0.0,
    }
}

/// A page with a ruled grid of `rows` from `top` down, each 20 points tall and its columns 100
/// wide, starting at x 50.
fn ruled(top: f64, rows: &[&[&str]]) -> Page {
    let cols = rows.iter().map(|r| r.len()).max().unwrap();
    let mut page = Page { width: 595.0, height: 842.0, ..Default::default() };
    let rule = |rect| Shape { rect, color: [0.0; 3], rule: true, dot: false };
    let (right, bottom) = (50.0 + cols as f64 * 100.0, top - rows.len() as f64 * 20.0);
    for r in 0..=rows.len() {
        let y = top - r as f64 * 20.0;
        page.shapes.push(rule([50.0, y - 0.25, right, y + 0.25]));
    }
    for c in 0..=cols {
        let x = 50.0 + c as f64 * 100.0;
        page.shapes.push(rule([x - 0.25, bottom, x + 0.25, top]));
    }
    for (r, row) in rows.iter().enumerate() {
        for (c, text) in row.iter().enumerate().filter(|(_, t)| !t.is_empty()) {
            page.blocks.push(block(text, 55.0 + c as f64 * 100.0, top - r as f64 * 20.0 - 16.0));
        }
    }
    page
}

fn made(pages: &[Page]) -> Workbook {
    let numbers: Vec<usize> = (1..=pages.len()).collect();
    xlsx(pages, &numbers, "Bill", "หน้า").expect("a workbook")
}

fn sheet(book: &Workbook, n: usize) -> String {
    part(&book.bytes, &format!("xl/worksheets/sheet{n}.xml"))
}

/// What a cell holds, with its type: `n:` a number, `s:` text, empty for a cell with nothing.
fn cell(xml: &str, name: &str) -> String {
    let at = xml.find(&format!("<c r=\"{name}\"")).unwrap_or_else(|| panic!("{name} in {xml}"));
    let end = xml[at..].find('>').unwrap() + at;
    if xml[..end].ends_with('/') {
        return String::new();
    }
    let body = &xml[end + 1..at + xml[at..].find("</c>").unwrap()];
    match body.strip_prefix("<v>") {
        Some(v) => format!("n:{}", v.strip_suffix("</v>").unwrap()),
        None => format!("s:{}", body.split_once("preserve\">").unwrap().1.split_once("</t>").unwrap().0),
    }
}

#[test]
fn a_table_is_a_sheet_with_numbers_and_codes() {
    let p = ruled(700.0, &[&["รหัส", "รายการ", "จำนวนเงิน"], &["0012", "ปากกา", "1,250.00"], &["1203", "ดินสอ", "(99.50)"]]);
    let book = made(&[p]);
    assert_eq!((book.sheets, book.cut_cells), (1, 0));
    let x = sheet(&book, 1);
    assert_eq!(cell(&x, "A1"), "s:รหัส");
    assert_eq!(cell(&x, "C2"), "n:1250.00");
    assert_eq!(cell(&x, "C3"), "n:-99.50");
    // A column of codes keeps its zeros, and its other codes with them.
    assert_eq!((cell(&x, "A2"), cell(&x, "A3")), ("s:0012".into(), "s:1203".into()));
    let book_xml = part(&book.bytes, "xl/workbook.xml");
    assert!(book_xml.contains("name=\"หน้า 1\""), "{book_xml}");
    let styles = part(&book.bytes, "xl/styles.xml");
    for want in ["formatCode=\"#,##0.00\"", "0.00;(0.00)", "TH Sarabun New", "<left style=\"thin\">"] {
        assert!(styles.contains(want), "{want} in {styles}");
    }
}

#[test]
fn every_part_is_named_and_every_style_exists() {
    let book = made(&[ruled(700.0, &[&["a", "1"], &["b", "2%"]]), ruled(500.0, &[&["c", "d", "e"], &["f", "g", "h"]])]);
    assert_eq!(book.sheets, 2);
    let types = part(&book.bytes, "[Content_Types].xml");
    let rels = part(&book.bytes, "xl/_rels/workbook.xml.rels");
    let styles = part(&book.bytes, "xl/styles.xml");
    let cells = styles.split_once("<cellXfs").unwrap().1.split_once("</cellXfs>").unwrap().0.matches("<xf ").count();
    for n in 1..=2 {
        assert!(types.contains(&format!("/xl/worksheets/sheet{n}.xml")) && rels.contains(&format!("worksheets/sheet{n}.xml")));
        for s in sheet(&book, n).split(" s=\"").skip(1) {
            assert!(s.split('"').next().unwrap().parse::<usize>().unwrap() < cells);
        }
    }
}

#[test]
fn a_cell_over_two_columns_is_merged() {
    let mut p = ruled(700.0, &[&["Heading", "", "x"], &["a", "b", "c"]]);
    // The rule between the first two columns starts below the first row.
    for s in p.shapes.iter_mut().filter(|s| (s.rect[0] - 149.75).abs() < 0.01) {
        s.rect[3] = 680.0;
    }
    let x = sheet(&made(&[p]), 1);
    assert!(x.contains("<mergeCells count=\"1\"><mergeCell ref=\"A1:B1\"/></mergeCells>"), "{x}");
    assert_eq!((cell(&x, "A1"), cell(&x, "B1"), cell(&x, "C1")), ("s:Heading".into(), String::new(), "s:x".into()));
}

/// A statement of many pages is one sheet, with its heading once; text between ends the table.
#[test]
fn a_table_that_runs_on_over_pages_is_one_sheet() {
    let head: &[&str] = &["Date", "Amount"];
    let mut one = ruled(700.0, &[head, &["1 May", "10"], &["2 May", "20"]]);
    let mut two = ruled(700.0, &[head, &["3 May", "30"]]);
    for (n, p) in [&mut one, &mut two].into_iter().enumerate() {
        p.blocks.push(block("ACME Bank", 50.0, 800.0));
        p.blocks.push(block(&format!("Page {} of 2", n + 1), 280.0, 30.0));
    }
    let book = made(&[one.clone(), two.clone()]);
    assert_eq!(book.sheets, 1);
    let x = sheet(&book, 1);
    assert_eq!(x.matches("<row ").count(), 4, "{x}");
    assert_eq!((cell(&x, "A4"), cell(&x, "B4")), ("s:3 May".into(), "n:30".into()));

    // The pages chosen don't follow each other.
    assert_eq!(xlsx(&[one.clone(), two.clone()], &[1, 5], "", "Page").unwrap().sheets, 2);
    // Another table's title stands over the second one.
    two.blocks.push(block("Savings account", 50.0, 720.0));
    assert_eq!(made(&[one, two]).sheets, 2);
}

#[test]
fn two_tables_on_a_page_have_sheets_of_their_own() {
    let mut p = ruled(700.0, &[&["a", "b"], &["1", "2"]]);
    let lower = ruled(400.0, &[&["c", "d"], &["3", "4"]]);
    p.blocks.extend(lower.blocks);
    p.shapes.extend(lower.shapes);
    let book = xlsx(&[p], &[7], "", "[Page]:/").unwrap();
    let names = part(&book.bytes, "xl/workbook.xml");
    assert!(names.contains("name=\"Page 7\"") && names.contains("name=\"Page 7 (2)\""), "{names}");
    assert_eq!((cell(&sheet(&book, 1), "A1"), cell(&sheet(&book, 2), "A1")), ("s:a".into(), "s:c".into()));
}

#[test]
fn no_table_makes_no_workbook() {
    let mut p = Page { width: 595.0, height: 842.0, ..Default::default() };
    assert_eq!(xlsx(&[], &[], "", "Page"), None);
    assert_eq!(xlsx(std::slice::from_ref(&p), &[1], "", "Page"), None);
    p.blocks.push(block("Only a line of text", 50.0, 700.0));
    assert_eq!(xlsx(&[p], &[1], "", "Page"), None);
}

/// Text from a stranger's file stays text: no formula, no broken XML, no cell Excel refuses.
#[test]
fn hostile_cells_are_kept_as_text() {
    let long = "ก".repeat(MAX_CELL_CHARS + 5);
    let mut p = ruled(700.0, &[&["=1+1", "<b>&\"\u{1}", "_x0041_"], &[&long, "x", "y"]]);
    p.blocks[0].size = f64::NAN;
    p.blocks[1].size = 1e300;
    p.blocks[2].color = [1.0; 3];
    let book = made(&[p]);
    let x = sheet(&book, 1);
    assert_eq!(cell(&x, "A1"), "s:=1+1");
    assert!(!x.contains("<f>"));
    assert_eq!(cell(&x, "B1"), "s:&lt;b&gt;&amp;&quot;");
    assert_eq!(cell(&x, "C1"), "s:_x005F_x0041_");
    assert_eq!((book.cut_cells, cell(&x, "A2").chars().count()), (1, MAX_CELL_CHARS + 2));
    assert!(!x.contains("NaN") && !x.contains("inf"));
    assert!(!part(&book.bytes, "xl/styles.xml").contains("FFFFFFFF"), "white text shows on the white sheet");
}

#[test]
fn columns_have_their_letters() {
    assert_eq!([0, 25, 26, 701, 702, 16_383].map(column), ["A", "Z", "AA", "ZZ", "AAA", "XFD"]);
}

/// Text at `x`, or ending there when `right`, with a box as wide as it is drawn.
fn set(text: &str, x: f64, y: f64, right: bool) -> Block {
    let w = text.chars().count() as f64 * 6.0;
    let x0 = if right { x - w } else { x };
    Block { rect: [x0, y, x0 + w, y + 12.0], ..block(text, x0, y) }
}

/// A table with no grid keeps every column, however each is set: amounts to the right under
/// headings to the left share no edge, and the first try left their column out.
#[test]
fn a_table_without_a_grid_keeps_amounts_set_to_the_right() {
    let mut p = Page { width: 595.0, height: 842.0, ..Default::default() };
    p.blocks.push(set("Sales by region", 50.0, 760.0, false));
    for (r, row) in
        [["Region", "Q1", "Q2", "Growth"], ["North", "1,200", "1,350", "12.5%"], ["South", "980", "1,010", "3.1%"], ["West", "30,500", "", "-4.9%"]]
            .iter()
            .enumerate()
    {
        let y = 720.0 - r as f64 * 18.0;
        p.blocks.push(set(row[0], 50.0, y, false));
        for (c, text) in row.iter().enumerate().skip(1).filter(|(_, t)| !t.is_empty()) {
            let left = 50.0 + c as f64 * 80.0;
            p.blocks.push(if r == 0 { set(text, left, y, false) } else { set(text, left + 76.0, y, true) });
        }
    }
    p.blocks.push(set("Figures are not audited.", 50.0, 600.0, false));
    let book = made(&[p]);
    let x = sheet(&book, 1);
    assert_eq!(x.matches("<row ").count(), 4, "{x}");
    let row = |n: usize| ["A", "B", "C", "D"].map(|c| cell(&x, &format!("{c}{n}")));
    assert_eq!(row(1), ["s:Region", "s:Q1", "s:Q2", "s:Growth"]);
    assert_eq!(row(2), ["s:North", "n:1200", "n:1350", "n:0.125"]);
    assert_eq!(row(4), ["s:West", "n:30500", "", "n:-0.049"]);
}

#[test]
fn a_total_that_reaches_over_columns_spans_them() {
    let mut p = Page { width: 595.0, height: 842.0, ..Default::default() };
    for (y, row) in [(700.0, ["Item", "Qty", "Price"]), (682.0, ["Pen", "2", "10"])] {
        for (x, t) in [50.0, 150.0, 250.0].iter().zip(row) {
            p.blocks.push(set(t, *x, y, false));
        }
    }
    p.blocks.push(set("Total for the whole order", 50.0, 664.0, false));
    let x = sheet(&made(&[p]), 1);
    assert!(x.contains("<mergeCell ref=\"A3:B3\"/>") && cell(&x, "A3") == "s:Total for the whole order", "{x}");
}

/// Prose is no table: two columns of paragraphs, words in another style, numbered lines, and a
/// signature beside a date.
#[test]
fn prose_and_lists_make_no_table() {
    let none = |blocks: Vec<Block>, what: &str| {
        let p = Page { width: 595.0, height: 842.0, blocks, ..Default::default() };
        assert_eq!(xlsx(&[p], &[1], "", "Page"), None, "{what}");
    };
    let tall = |x: f64| Block { rect: [x, 400.0, x + 200.0, 700.0], ..block("A column of a newspaper", x, 400.0) };
    none(vec![tall(50.0), tall(300.0)], "newspaper");
    let line = |y: f64| [set("The next word", 50.0, y, false), set("stands", 131.0, y, false), set("out", 170.0, y, false)];
    none([700.0, 685.0, 670.0].into_iter().flat_map(line).collect(), "words in bold");
    let item = |n: usize| [set(&format!("{n}."), 50.0, 700.0 - n as f64 * 15.0, false), set("Do this thing", 75.0, 700.0 - n as f64 * 15.0, false)];
    none((1..6).flat_map(item).collect(), "a list");
    none(
        vec![set("Signed", 50.0, 100.0, false), set("Date", 300.0, 100.0, false), set("(name)", 50.0, 85.0, false), set("1 May", 300.0, 85.0, false)],
        "signature",
    );
}

/// A cell's words in two fonts have tops of their own: they still read from left to right.
#[test]
fn a_cells_words_read_from_left_to_right() {
    let mut p = ruled(700.0, &[&["x", "a"], &["y", "b"]]);
    for (text, x0, x1, up) in [("กระดาษ", 60.0, 95.0, 1.0), ("A4 80", 98.0, 120.0, -1.0), ("แกรม", 123.0, 145.0, 1.0)] {
        p.blocks.push(Block { rect: [x0, 684.0 + up, x1, 696.0 + up], ..block(text, 0.0, 0.0) });
    }
    p.blocks.remove(0);
    for (text, x0, x1) in [("ราคา", 155.0, 175.0), ("หน่วย", 178.0, 200.0), ("/", 175.0, 178.0)] {
        p.blocks.push(Block { rect: [x0, 664.0, x1, if text == "/" { 674.0 } else { 676.0 }], ..block(text, 0.0, 0.0) });
    }
    p.blocks.retain(|b| b.text != "b");
    let x = sheet(&made(&[p]), 1);
    assert_eq!((cell(&x, "A1"), cell(&x, "B2")), ("s:กระดาษ A4 80 แกรม".into(), "s:ราคา/หน่วย".into()));
}

/// An amount as wide as its cell touches both sides: it is set to the right like the others in
/// its column, not to the left.
#[test]
fn an_amount_that_fills_its_cell_is_set_like_its_column() {
    let mut p = ruled(700.0, &[&["Pen", ""], &["Paper", ""], &["Words", "to the left"]]);
    for (text, x0, y) in [("1,055.00", 200.0, 684.0), ("15,000.00", 152.0, 664.0)] {
        p.blocks.push(Block { rect: [x0, y, 247.0, y + 12.0], ..block(text, x0, y) });
    }
    let x = sheet(&made(&[p]), 1);
    let style = |name: &str| x.split_once(&format!("<c r=\"{name}\" s=\"")).unwrap().1.split_once('"').unwrap().0.to_string();
    assert_eq!(style("B1"), style("B2"), "{x}");
    assert_ne!(style("B1"), style("B3"), "{x}");
}

/// A sheet prints on paper turned as its page is, no wider than the paper: the last column of a
/// table that filled its page would print on a page of its own.
#[test]
fn a_sheet_prints_as_wide_as_its_page() {
    let mut wide = ruled(400.0, &[&["a", "b"], &["c", "d"]]);
    (wide.width, wide.height) = (842.0, 595.0);
    let book = made(&[wide, ruled(700.0, &[&["a", "b", "c"], &["1", "2", "3"]])]);
    for (n, turned) in [(1, "landscape"), (2, "portrait")] {
        let x = sheet(&book, n);
        assert!(x.contains("fitToPage=\"1\"") && x.contains(&format!("orientation=\"{turned}\" fitToWidth=\"1\" fitToHeight=\"0\"")), "{x}");
    }
}
