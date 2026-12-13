//! Thai edition: Format text on a selected part of an added Thai text box changes that part
//! only, through the steps a person takes: Edit text & images, double-click the box, select a
//! part, pick formats one after another, click out.

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use pdfcraft_engine::{AddedText, Edit, FontFamily, Session};
use pdfcraft_ui_egui::PdfCraftApp;

const WHOLE: &str = "แทนข้าพเจ้า เสร็จการ และ";
const PART: &str = "เสร็จการ";

/// A blank A4 page with one added box of `whole` in TH Sarabun PSK, across user space y 690–710.
fn page_with_a_thai_box() -> Vec<u8> {
    page_with(WHOLE)
}

fn page_with(whole: &str) -> Vec<u8> {
    let mut s = Session::new();
    let pdf = s.create_blank(595.0, 842.0, 1).unwrap();
    let id = s.open("blank.pdf", None, pdf, None).unwrap();
    let text = AddedText { text: whole.into(), rect: [60.0, 690.0, 540.0, 710.0], family: FontFamily::Sarabun, size: 16.0, ..Default::default() };
    s.apply(id, Edit::AddText { page: 0, text }).unwrap();
    s.save_bytes(id).unwrap().to_vec()
}

fn harness_bytes(bytes: Vec<u8>) -> Harness<'static, PdfCraftApp> {
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = PdfCraftApp::new();
        app.set_option("language", "en").unwrap();
        app.open_bytes("doc.pdf", None, bytes.clone()).unwrap();
        app.set_option("zoom", "80").unwrap();
        app
    });
    crate::support::settle(&mut h);
    h
}

/// The four button events of a double click, each with its own close time.
fn double_click(h: &mut Harness<'static, PdfCraftApp>, at: egui::Pos2) {
    let start = h.ctx.input(|i| i.time) + 1.0;
    for (k, pressed) in [true, false, true, false].into_iter().enumerate() {
        let input = h.input_mut();
        input.time = Some(start + 0.03 * (k + 1) as f64);
        input.events.push(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.step();
    }
}

fn click(h: &mut Harness<'static, PdfCraftApp>, at: egui::Pos2) {
    h.hover_at(at);
    h.run_steps(1);
    let start = h.ctx.input(|i| i.time) + 1.0;
    for (k, pressed) in [true, false].into_iter().enumerate() {
        let input = h.input_mut();
        input.time = Some(start + 0.03 * (k + 1) as f64);
        input.events.push(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.step();
    }
}

/// A point of the page given in user space (y up), on screen.
fn at(h: &Harness<'static, PdfCraftApp>, x: f32, y: f32) -> egui::Pos2 {
    let r = h.state().views[0].page_screen_rect(0).expect("on screen");
    egui::pos2(r.left() + x / 595.0 * r.width(), r.top() + (842.0 - y) / 842.0 * r.height())
}

/// The text selected in the open paragraph editor.
fn selected(h: &Harness<'static, PdfCraftApp>) -> Option<String> {
    let ed = h.state().views[0].line_editor.as_ref()?;
    ed.selection.as_ref().and_then(|r| ed.text.get(r.clone())).map(str::to_owned)
}

/// Bold, Underline and a colour, one after another, on "เสร็จการ" selected in an added box: each
/// reaches that part only, the box becoming text of the page, and the part stays selected for the
/// next choice. Before, Bold and Underline went to the whole box (an added box has one look).
#[test]
fn bold_underline_and_colour_on_a_selected_part_of_a_thai_box_change_that_part_only() {
    if FontFamily::Sarabun.craft(false, false).is_none() || FontFamily::Sarabun.craft(true, false).is_none() {
        return; // built without craft-fonts
    }
    let mut h = harness_bytes(page_with_a_thai_box());
    assert!(h.state_mut().execute("edit.edit_text"));
    h.run_steps(4);
    let p = at(&h, 90.0, 700.0);
    h.hover_at(p);
    h.run_steps(2);
    double_click(&mut h, p);
    h.run_steps(4);
    assert!(h.state().views[0].content.draft.is_some(), "the box is open for typing");
    // "แทนข้าพเจ้า " is ten letters as the caret steps (a tone mark goes with its consonant).
    h.key_press_modifiers(Modifiers::COMMAND, Key::Home);
    h.run_steps(1);
    for _ in 0..10 {
        h.key_press(Key::ArrowRight);
        h.run_steps(1);
    }
    for _ in 0..7 {
        h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowRight);
        h.run_steps(1);
    }
    h.run_steps(1);
    let draft = h.state().views[0].content.draft.clone().unwrap();
    assert_eq!(draft.selection.as_ref().and_then(|r| draft.text.get(r.clone())), Some(PART));

    h.get_by_label("Bold").click();
    h.run_steps(6);
    assert_eq!(selected(&h).as_deref(), Some(PART), "the paragraph it became opens with the part selected");
    h.get_by_label("Underline").click();
    h.run_steps(6);
    assert_eq!(selected(&h).as_deref(), Some(PART), "still selected after a second choice");
    h.get_by_label("Colour").click();
    h.run_steps(3);
    h.get_by_label("Red").click();
    h.run_steps(6);
    // Click out, on empty page below.
    let out = at(&h, 300.0, 300.0);
    click(&mut h, out);
    h.run_steps(6);

    let id = h.state().views[0].id;
    let doc = h.state().session.get(id).unwrap();
    assert!(doc.added().is_empty(), "the box is text of the page now");
    let lines = doc.text_lines(0);
    let red = |c: [f64; 3]| c[0] > 0.8 && c[1] < 0.3;
    let part = lines.iter().find(|l| l.text.contains("เสร็จ")).unwrap_or_else(|| panic!("{lines:?}"));
    assert!(part.bold && red(part.color), "the part is bold and red: {lines:?}");
    assert!(!part.text.contains("แทน") && !part.text.contains("และ"), "and alone: {lines:?}");
    assert!(lines.iter().filter(|l| !l.text.contains("เสร็จ")).all(|l| !l.bold && !red(l.color)), "the rest as it was: {lines:?}");
    let blocks = doc.text_blocks(0);
    let b = blocks.iter().find(|b| b.editor_text.contains(PART)).unwrap();
    let underlined: Vec<&str> = b.underlined_parts.iter().filter_map(|r| b.editor_text.get(r.clone())).collect();
    assert_eq!(underlined, vec![PART], "only the part is underlined: {b:?}");
}

/// A bigger size on a part of a full-width row rewraps it: the part stays selected all the same
/// (its text changed only where the rows break), so Bold after it reaches the part, not the row.
#[test]
fn bold_after_a_size_that_rewraps_the_row_still_reaches_the_part() {
    if FontFamily::Sarabun.craft(false, false).is_none() || FontFamily::Sarabun.craft(true, false).is_none() {
        return; // built without craft-fonts
    }
    let row = "แทนข้าพเจ้าจนเสร็จการ และข้าพเจ้ายอมรับผิดชอบในการที่ผู้รับมอบอำนาจได้ทำไปตามที่มอบอำนาจนี้ เสมือนหนึ่งข้าพเจ้าได้ทำการด้วยตนเอง";
    let mut h = harness_bytes(page_with(row));
    assert!(h.state_mut().execute("edit.edit_text"));
    h.run_steps(4);
    let p = at(&h, 90.0, 700.0);
    h.hover_at(p);
    h.run_steps(2);
    double_click(&mut h, p);
    h.run_steps(4);
    // To the start of the box: up past its first row, then Home.
    for _ in 0..3 {
        h.key_press(Key::ArrowUp);
        h.run_steps(1);
    }
    h.key_press(Key::Home);
    h.run_steps(1);
    // "แทนข้าพเจ้าจน" is eleven caret steps, "เสร็จการ" seven.
    for _ in 0..11 {
        h.key_press(Key::ArrowRight);
        h.run_steps(1);
    }
    for _ in 0..7 {
        h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowRight);
        h.run_steps(1);
    }
    h.run_steps(1);
    let draft = h.state().views[0].content.draft.clone().unwrap();
    assert_eq!(draft.selection.as_ref().and_then(|r| draft.text.get(r.clone())), Some(PART));
    h.get_by_label("Common font sizes").click();
    h.run_steps(3);
    h.get_by_label("28 pt").click();
    h.run_steps(6);
    assert_eq!(selected(&h).as_deref(), Some(PART), "still selected after the size");
    h.get_by_label("Bold").click();
    h.run_steps(6);
    // A size again, now in the open paragraph; the part stays selected for Italic.
    h.get_by_label("Common font sizes").click();
    h.run_steps(3);
    h.get_by_label("16 pt").click();
    h.run_steps(6);
    assert_eq!(selected(&h).as_deref(), Some(PART), "still selected after a second size");
    h.get_by_label("Italic").click();
    h.run_steps(6);
    let out = at(&h, 300.0, 300.0);
    click(&mut h, out);
    h.run_steps(6);
    let id = h.state().views[0].id;
    let lines = h.state().session.get(id).unwrap().text_lines(0);
    let part = lines.iter().find(|l| l.text.contains("เสร็จ")).unwrap_or_else(|| panic!("{lines:?}"));
    assert!(part.bold && part.italic && (part.size - 16.0).abs() < 0.1, "the part is bold, italic and 16 pt: {lines:?}");
    assert!(
        lines.iter().filter(|l| !l.text.contains("เสร็จ")).all(|l| !l.bold && !l.italic && (l.size - 16.0).abs() < 0.1),
        "the rest as it was: {lines:?}"
    );
}

/// Bold, then Italic, on all of a paragraph whose part is red: every letter turns bold and
/// italic, and the red part stays red and the rest black. Before, the whole paragraph took the
/// first part's colour (the owner's "โดยหนังสือฉบับนี้" turned red).
#[test]
fn bold_and_italic_on_all_of_a_partly_coloured_paragraph_keep_its_colours() {
    if FontFamily::Sarabun.craft(false, false).is_none() || FontFamily::Sarabun.craft(true, true).is_none() {
        return; // built without craft-fonts
    }
    let mut h = harness_bytes(page_with("เสร็จการ และข้าพเจ้า"));
    assert!(h.state_mut().execute("edit.edit_text"));
    h.run_steps(4);
    let p = at(&h, 90.0, 700.0);
    h.hover_at(p);
    h.run_steps(2);
    double_click(&mut h, p);
    h.run_steps(4);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Home);
    h.run_steps(1);
    for _ in 0..7 {
        h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowRight);
        h.run_steps(1);
    }
    h.run_steps(1);
    h.get_by_label("Colour").click();
    h.run_steps(3);
    h.get_by_label("Red").click();
    h.run_steps(6);
    assert_eq!(selected(&h).as_deref(), Some(PART), "the red part, selected in the paragraph it became");
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(2);
    h.get_by_label("Bold").click();
    h.run_steps(6);
    h.get_by_label("Italic").click();
    h.run_steps(6);
    let out = at(&h, 300.0, 300.0);
    click(&mut h, out);
    h.run_steps(6);
    let id = h.state().views[0].id;
    let lines = h.state().session.get(id).unwrap().text_lines(0);
    let red = |c: [f64; 3]| c[0] > 0.8 && c[1] < 0.3;
    assert!(lines.iter().all(|l| l.text.trim().is_empty() || (l.bold && l.italic)), "all bold and italic: {lines:?}");
    let part = lines.iter().find(|l| l.text.contains("เสร็จ")).unwrap_or_else(|| panic!("{lines:?}"));
    assert!(red(part.color), "the part stays red: {lines:?}");
    assert!(lines.iter().filter(|l| l.text.contains("ข้า")).all(|l| !red(l.color)), "the rest stays black: {lines:?}");
}

/// A page of `content` drawn in Helvetica, A4.
fn page_of(content: &str) -> Vec<u8> {
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 595 842] >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_string(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len() + 1),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    let mut pdf = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let xref = pdf.len();
    pdf.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
    for o in offsets {
        pdf.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).as_bytes());
    pdf
}

/// A paragraph open for typing is outlined as wide as its box, not only as its text (owner's
/// report, 2026-12-12): a larger font wrapped the row, its text then ended short of its box, and
/// the outline shrank to the text, as if the box had.
#[test]
fn an_open_paragraph_is_outlined_as_wide_as_its_box() {
    let mut h = harness_bytes(page_of("/PCBox <</W 400/H 14>> BDC BT /F1 12 Tf 72 700 Td (Short row) Tj ET EMC"));
    assert!(h.state_mut().execute("edit.edit_text"));
    h.run_steps(4);
    let p = at(&h, 80.0, 704.0);
    h.hover_at(p);
    h.run_steps(2);
    double_click(&mut h, p);
    h.run_steps(6);
    assert!(h.state().views[0].line_editor.is_some(), "the paragraph is open for typing");
    let page = h.state().views[0].page_screen_rect(0).expect("on screen");
    let outline = h
        .output()
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Rect(r) if r.stroke.width == 1.5 && r.rect.expand(1.0).contains(p) => Some(r.rect),
            _ => None,
        })
        .max_by(|a, b| a.width().total_cmp(&b.width()))
        .expect("the open paragraph is outlined");
    let box_width = 400.0 / 595.0 * page.width();
    assert!(outline.width() >= box_width - 2.0, "outline {} wide, its box {box_width}", outline.width());
}

/// A drag across a word drawn in two pieces selects all of it (owner's report, 2026-12-13): "00)"
/// was drawn as "00" and ")" with a wide space after them, the editor spread the word over the
/// space too, and a drag that ended just past ")" left it out, so a colour chosen next missed it.
#[test]
fn a_drag_to_the_end_of_a_word_drawn_in_pieces_selects_all_of_it() {
    let mut h = harness_bytes(page_of(
        "BT /F1 20 Tf 72 700 Td (00) Tj ET BT /F1 20 Tf 94.24 700 Td [(\\)) -2000 ( )] TJ ET BT /F1 20 Tf 200 700 Td (next) Tj ET",
    ));
    assert!(h.state_mut().execute("edit.edit_text"));
    h.run_steps(4);
    let p = at(&h, 80.0, 706.0);
    h.hover_at(p);
    h.run_steps(2);
    double_click(&mut h, p);
    h.run_steps(6);
    let text = h.state().views[0].line_editor.as_ref().map(|ed| ed.text.clone());
    assert!(text.as_deref().is_some_and(|t| t.starts_with("00)")), "the paragraph is open for typing: {text:?}");
    // From the left edge of the first "0" to just past ")", which ends at x 100.9.
    h.run_steps(20); // not a third click of the double click
    let (from, to) = (at(&h, 72.5, 706.0), at(&h, 102.0, 706.0));
    h.hover_at(from);
    h.run_steps(2);
    h.input_mut().events.push(egui::Event::PointerButton {
        pos: from,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    h.step();
    for k in 1..=8 {
        h.hover_at(from + (to - from) * (k as f32 / 8.0));
        h.step();
    }
    h.input_mut().events.push(egui::Event::PointerButton {
        pos: to,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(3);
    assert_eq!(selected(&h).as_deref().map(str::trim_end), Some("00)"));
}
