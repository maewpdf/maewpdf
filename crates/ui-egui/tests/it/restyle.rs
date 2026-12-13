//! Thai edition: Format text for several selected text boxes at once, and the format painter.

use egui::{Key, Modifiers, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use pdfcraft_ui_egui::PdfCraftApp;

/// "Alpha" and "Bravo" in Helvetica 12 and "Charlie" in Helvetica-Bold 18, on a 200 × 300 page.
fn paragraphs() -> Vec<u8> {
    page_with("BT /F1 12 Tf 20 280 Td (Alpha) Tj ET BT /F1 12 Tf 20 220 Td (Bravo) Tj ET BT /F2 18 Tf 20 130 Td (Charlie) Tj ET")
}

/// A 200 × 300 page drawing `body`, with Helvetica as /F1 and Helvetica-Bold as /F2.
fn page_with(body: &str) -> Vec<u8> {
    let objs = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [4 0 R] /Count 1 /MediaBox [0 0 200 300] >>".to_string(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /Contents 5 0 R /Resources << /Font << /F1 3 0 R /F2 6 0 R >> >> >>".to_string(),
        format!("<< /Length {} >>\nstream\n{body}\nendstream", body.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold >>".to_string(),
    ];
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for o in offsets {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).as_bytes());
    out
}

/// The app with [`paragraphs`] open in Edit text & images.
fn harness() -> Harness<'static, PdfCraftApp> {
    harness_with(paragraphs())
}

/// The app with `bytes` open in Edit text & images.
fn harness_with(bytes: Vec<u8>) -> Harness<'static, PdfCraftApp> {
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = PdfCraftApp::new();
        app.set_option("language", "en").unwrap();
        app.open_bytes("looks.pdf", None, bytes).expect("opens");
        app
    });
    h.run_steps(4);
    assert!(h.state_mut().execute("edit.edit_text"));
    h.run_steps(2);
    h
}

/// The screen point on a paragraph whose baseline is `y` up the page.
fn at(h: &Harness<'static, PdfCraftApp>, y: f32) -> Pos2 {
    let r = h.state().views[0].page_screen_rect(0).expect("on screen");
    egui::pos2(r.left() + 30.0 / 200.0 * r.width(), r.top() + (300.0 - y - 4.0) / 300.0 * r.height())
}

fn click(h: &mut Harness<'static, PdfCraftApp>, pos: Pos2, modifiers: Modifiers) {
    h.event(egui::Event::PointerMoved(pos));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers });
        h.run_steps(1);
    }
    h.run_steps(3);
}

/// Each paragraph: its text, font and size. The three are far enough apart to stay three at 18 pt, and all
/// near the top of the page, on screen.
fn looks(h: &Harness<'static, PdfCraftApp>) -> Vec<(String, String, f64)> {
    let app = h.state();
    let doc = app.session.get(app.views[0].id).unwrap();
    doc.text_blocks(0).into_iter().map(|b| (b.text, b.base_font, (b.size * 10.0).round() / 10.0)).collect()
}

fn look<'a>(all: &'a [(String, String, f64)], text: &str) -> (&'a str, f64) {
    let l = all.iter().find(|l| l.0 == text).unwrap_or_else(|| panic!("{text} in {all:?}"));
    (l.1.as_str(), l.2)
}

/// Two paragraphs selected with a click and a Shift+click: Format text shows, and Bold makes both
/// bold in one undo step, keeping their sizes; the one not selected stays as it was, and the two
/// stay selected.
#[test]
fn bold_from_format_text_applies_to_every_selected_paragraph_in_one_step() {
    let mut h = harness();
    let (alpha, bravo) = (at(&h, 280.0), at(&h, 220.0));
    click(&mut h, alpha, Modifiers::NONE);
    click(&mut h, bravo, Modifiers::SHIFT);
    h.get_by_label("2 objects selected");
    h.get_by_label("2 text boxes");
    h.get_by_label("Bold").click();
    h.run_steps(5);
    let all = looks(&h);
    assert_eq!(look(&all, "Alpha"), ("Helvetica-Bold", 12.0), "{all:?}");
    assert_eq!(look(&all, "Bravo"), ("Helvetica-Bold", 12.0), "{all:?}");
    assert_eq!(look(&all, "Charlie"), ("Helvetica-Bold", 18.0), "{all:?}");
    assert_eq!(h.state().session.get(h.state().views[0].id).unwrap().can_undo(), Some("Edit text"));
    h.get_by_label("2 objects selected");
    assert!(h.state_mut().execute("edit.undo"));
    h.run_steps(3);
    let all = looks(&h);
    assert_eq!((look(&all, "Alpha").0, look(&all, "Bravo").0), ("Helvetica", "Helvetica"), "one undo step brings both back: {all:?}");
}

/// The format painter takes the selected paragraph's look (bold, 18 pt) for the next paragraph
/// clicked, once; double-clicked, for every paragraph clicked until Esc.
#[test]
fn the_format_painter_gives_a_paragraph_the_look_of_another() {
    let mut h = harness();
    let (alpha, bravo, charlie) = (at(&h, 280.0), at(&h, 220.0), at(&h, 130.0));
    click(&mut h, charlie, Modifiers::NONE);
    h.get_by_label("Format painter").click();
    h.run_steps(2);
    click(&mut h, alpha, Modifiers::NONE);
    let all = looks(&h);
    assert_eq!(look(&all, "Alpha"), ("Helvetica-Bold", 18.0), "{all:?}");
    // Once: the next click selects, it formats nothing.
    click(&mut h, bravo, Modifiers::NONE);
    assert_eq!(look(&looks(&h), "Bravo"), ("Helvetica", 12.0));
    // Kept with a double click: Bravo gets it too, then Esc puts the painter down.
    click(&mut h, charlie, Modifiers::NONE);
    let button = h.get_by_label("Format painter").rect().center();
    let start = h.ctx.input(|i| i.time) + 1.0;
    for (k, pressed) in [true, false, true, false].into_iter().enumerate() {
        let input = h.input_mut();
        input.time = Some(start + 0.03 * (k + 1) as f64);
        input.events.push(egui::Event::PointerButton { pos: button, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.step();
    }
    h.run_steps(2);
    click(&mut h, bravo, Modifiers::NONE);
    assert_eq!(look(&looks(&h), "Bravo"), ("Helvetica-Bold", 18.0));
    h.key_press(Key::Escape);
    h.run_steps(2);
    let before = looks(&h);
    click(&mut h, alpha, Modifiers::NONE);
    assert_eq!(looks(&h), before, "after Esc a click only selects");
}

/// Resting the pointer on a colour in Format text previews it on every selected paragraph, not on
/// the one left out; moving away takes it back, and nothing is applied.
#[test]
fn format_text_previews_on_every_selected_paragraph() {
    // It draws with the GPU, which only one test may use at a time: two at once crashed the run.
    let _gpu = crate::gpu();
    let mut h = harness();
    let (alpha, bravo) = (at(&h, 280.0), at(&h, 220.0));
    click(&mut h, alpha, Modifiers::NONE);
    click(&mut h, bravo, Modifiers::SHIFT);
    h.get_by_label("2 text boxes");
    let r = h.state().views[0].page_screen_rect(0).expect("on screen");
    // The paragraph whose baseline is `y` up the page, `size` points tall.
    let area = |y: f32, size: f32| {
        egui::Rect::from_min_max(
            egui::pos2(r.left() + 18.0 / 200.0 * r.width(), r.top() + (300.0 - y - size) / 300.0 * r.height()),
            egui::pos2(r.left() + 90.0 / 200.0 * r.width(), r.top() + (300.0 - y + 3.0) / 300.0 * r.height()),
        )
    };
    let red_in = |pixels: &image::RgbaImage, a: egui::Rect| {
        (a.top() as u32..a.bottom() as u32)
            .flat_map(|y| (a.left() as u32..a.right() as u32).map(move |x| (x, y)))
            .filter(|(x, y)| pixels.get_pixel_checked(*x, *y).is_some_and(|p| p.0[0] > 170 && p.0[1] < 90 && p.0[2] < 90))
            .count()
    };
    let reds = |h: &mut Harness<'static, PdfCraftApp>| {
        let pixels = h.render().unwrap();
        (red_in(&pixels, area(280.0, 12.0)), red_in(&pixels, area(220.0, 12.0)), red_in(&pixels, area(130.0, 18.0)))
    };
    assert_eq!(reds(&mut h), (0, 0, 0), "black text to start with");
    h.get_by_label("Colour").click();
    h.run_steps(2);
    let swatch = h.get_by_label("Red").rect();
    // The pointer has to rest a moment; the harness's clock moves only when told to.
    let tick = |h: &mut Harness<'static, PdfCraftApp>| {
        let now = h.ctx.input(|i| i.time);
        h.input_mut().time = Some(now + 0.1);
        h.run_steps(1);
    };
    h.hover_at(swatch.center());
    for _ in 0..6 {
        tick(&mut h);
    }
    // The preview is the page rendered with the change (Thai edition), which takes a moment on
    // the renderer's own thread: wait for it, but not forever.
    let mut seen = reds(&mut h);
    for _ in 0..100 {
        if seen.0 > 30 && seen.1 > 30 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
        tick(&mut h);
        seen = reds(&mut h);
    }
    let (a, b, c) = seen;
    assert!(a > 30 && b > 30, "both selected paragraphs preview the colour: {a}, {b}");
    assert_eq!(c, 0, "the paragraph left out doesn't");
    h.hover_at(egui::pos2(r.right() - 10.0, r.bottom() - 10.0));
    for _ in 0..4 {
        tick(&mut h);
    }
    assert_eq!(reds(&mut h), (0, 0, 0), "moving away takes the preview back");
    assert_eq!(h.state().session.get(h.state().views[0].id).unwrap().can_undo(), None, "a preview applies nothing");
}

/// Owner's report (Thai edition): a selected paragraph, not opened, could be underlined from
/// Format text but not plain again. The button shows its underline and takes it off.
#[test]
fn a_selected_paragraph_loses_its_underline_from_format_text() {
    let mut h = harness();
    let alpha = at(&h, 280.0);
    click(&mut h, alpha, Modifiers::NONE);
    h.get_by_label("1 object selected");
    let underlined = |h: &Harness<'static, PdfCraftApp>| {
        let app = h.state();
        let doc = app.session.get(app.views[0].id).unwrap();
        doc.text_blocks(0).into_iter().find(|b| b.text == "Alpha").is_some_and(|b| b.underlined)
    };
    h.get_by_label("Underline").click();
    h.run_steps(5);
    assert!(underlined(&h), "underlined");
    h.get_by_label("1 object selected");
    h.get_by_label("Underline").click();
    h.run_steps(5);
    assert!(!underlined(&h), "plain again");
}

/// Owner's report (Thai edition): a row with room left of it in its box (its left edge dragged
/// out) showed as left-aligned, so Align left from Format text changed nothing; centre and right
/// did. Align left now takes it to the box's left edge, the box as it was. A row right-aligned in
/// its box shows as right.
#[test]
fn align_left_takes_a_row_to_its_boxs_left_edge() {
    let mut h = harness();
    let block = |h: &Harness<'static, PdfCraftApp>| {
        let app = h.state();
        let doc = app.session.get(app.views[0].id).unwrap();
        doc.text_blocks(0).into_iter().find(|b| b.text == "Alpha").expect("Alpha")
    };
    let before = block(&h);
    let index = {
        let app = h.state();
        let doc = app.session.get(app.views[0].id).unwrap();
        doc.text_blocks(0).iter().position(|b| b.text == "Alpha").unwrap()
    };
    let w = before.rect[2] - before.rect[0];
    let style = pdfcraft_engine::BlockStyle { width: Some(w + 100.0), left_room: Some(100.0), ..Default::default() };
    h.state_mut().apply_edit(pdfcraft_engine::Edit::EditTextBlock { page: 0, block: index, text: before.reflow_text.clone(), style });
    h.run_steps(3);
    let boxed = block(&h);
    let f = boxed.frame.expect("a box of its own");
    assert!((boxed.rect[0] - (f[0] + 100.0)).abs() < 1.0, "room left of it: {:?} in {f:?}", boxed.rect);
    // Selected on its text, which is where it still sits.
    let alpha = at(&h, 280.0);
    click(&mut h, alpha, Modifiers::NONE);
    h.get_by_label("1 object selected");
    h.get_by_label("Alignment").click();
    h.run_steps(2);
    h.get_by_label("Align left").click();
    h.run_steps(5);
    let left = block(&h);
    assert!((left.rect[0] - f[0]).abs() < 1.0, "at the box's left edge: {:?} in {f:?}", left.rect);
    assert!(left.frame.is_some_and(|g| (g[0] - f[0]).abs() < 1.0 && (g[2] - f[2]).abs() < 1.0), "the box as it was: {:?}", left.frame);

    // Room either side, more to the right: it shows as left, and Align left clicked again (the
    // alignment already shown) still takes it to the box's left edge.
    let style = pdfcraft_engine::BlockStyle { width: Some(w + 160.0), left_room: Some(40.0), ..Default::default() };
    h.state_mut().apply_edit(pdfcraft_engine::Edit::EditTextBlock { page: 0, block: index, text: left.reflow_text.clone(), style });
    h.run_steps(3);
    let roomy = block(&h);
    let g = roomy.frame.expect("a box of its own");
    assert!((roomy.rect[0] - (g[0] + 40.0)).abs() < 1.0 && g[2] - roomy.rect[2] > 60.0, "room either side: {:?} in {g:?}", roomy.rect);
    let alpha = at(&h, 280.0);
    click(&mut h, alpha, Modifiers::NONE);
    h.get_by_label("1 object selected");
    h.get_by_label("Alignment").click();
    h.run_steps(2);
    h.get_by_label("Align left").click();
    h.run_steps(5);
    let again = block(&h);
    assert!((again.rect[0] - g[0]).abs() < 1.0, "at the box's left edge again: {:?} in {g:?}", again.rect);
}

/// Owner's request (Thai edition): Text direction for a paragraph of the page, selected with a
/// click. It becomes an added text box with its text, turned, in one undo step, and stays selected.
#[test]
fn a_selected_paragraph_turns_vertical_as_an_added_box() {
    let mut h = harness();
    let bravo = at(&h, 220.0);
    click(&mut h, bravo, Modifiers::NONE);
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Text direction").click();
    h.run_steps(2);
    h.get_by_label("Vertical, letters upright").click();
    h.run_steps(5);
    let app = h.state();
    let doc = app.session.get(app.views[0].id).unwrap();
    assert!(doc.text_blocks(0).iter().all(|b| b.text != "Bravo"), "the paragraph went: {:?}", looks(&h));
    let turned: Vec<_> = doc
        .added()
        .iter()
        .filter_map(|a| match &a.content {
            pdfcraft_engine::AddedContent::Text(t) => Some(t.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(turned.len(), 1);
    assert_eq!(turned[0].text, "Bravo");
    assert_eq!(turned[0].direction, pdfcraft_engine::TextDirection::Stacked);
    let r = turned[0].rect;
    assert!(r[3] - r[1] > r[2] - r[0], "taller than wide: {r:?}");
    assert_eq!(doc.can_undo(), Some("Edit text"));
    h.get_by_label("1 object selected");
    assert!(h.state_mut().execute("edit.undo"));
    h.run_steps(3);
    let app = h.state();
    let doc = app.session.get(app.views[0].id).unwrap();
    assert!(doc.added().is_empty() && doc.text_blocks(0).iter().any(|b| b.text == "Bravo"), "one undo brings it back");
}

/// Owner's report (Thai edition): a heading of several colours turned upright came out in its first
/// part's colour throughout. Each part keeps its look, turned either way, and typing into the box
/// afterwards keeps the parts on their words.
#[test]
fn a_paragraph_of_several_looks_keeps_them_turned() {
    for choice in ["Vertical, letters upright", "Vertical, turned 90°"] {
        let mut h = harness_with(page_with("BT /F1 12 Tf 1 0 0 rg 20 220 Td (Red ) Tj /F2 12 Tf 0 0 1 rg (Blue) Tj ET"));
        let red = at(&h, 220.0);
        click(&mut h, red, Modifiers::NONE);
        h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Text direction").click();
        h.run_steps(2);
        h.get_by_label(choice).click();
        h.run_steps(5);
        let turned = |h: &Harness<'static, PdfCraftApp>| {
            let app = h.state();
            let doc = app.session.get(app.views[0].id).unwrap();
            doc.added()
                .iter()
                .find_map(|a| match &a.content {
                    pdfcraft_engine::AddedContent::Text(t) => Some((a.page, t.clone())),
                    _ => None,
                })
                .expect("turned into a box")
        };
        let (page, t) = turned(&h);
        assert_eq!(t.text, "Red Blue", "{choice}");
        let part = |t: &pdfcraft_engine::AddedText, at: usize| t.runs.iter().find(|r| r.chars.contains(&at)).cloned();
        let first = part(&t, 0).expect("a part for Red");
        let last = part(&t, 5).expect("a part for Blue");
        assert_eq!((first.color, first.bold), ([1.0, 0.0, 0.0], false), "{choice}: {:?}", t.runs);
        assert_eq!((last.color, last.bold), ([0.0, 0.0, 1.0], true), "{choice}: {:?}", t.runs);
        // Typed into: "Red " gets an "x", and Blue is still blue and bold.
        let index = 0;
        let typed = pdfcraft_engine::AddedText { text: "Redx Blue".into(), ..t.clone() };
        h.state_mut().apply_edit(pdfcraft_engine::Edit::UpdateContent { page, index, content: pdfcraft_engine::AddedContent::Text(typed) });
        h.run_steps(3);
        let (_, after) = turned(&h);
        // The last letter of Blue: still in Blue's part, which moved on with the typing.
        let blue = part(&after, 8).expect("Blue still has its part");
        let x = part(&after, 3).expect("the x typed has a part");
        assert_eq!(x.color, [1.0, 0.0, 0.0], "typed after Red, it is red: {:?}", after.runs);
        assert_eq!((blue.color, blue.bold), ([0.0, 0.0, 1.0], true), "{choice}: {:?}", after.runs);
        assert!(after.runs.iter().all(|r| r.chars.end <= 9), "no part past the text: {:?}", after.runs);
    }
}

/// Owner's report (Thai edition): a heading with an underlined part, turned upright and back, left
/// that part's underline on the page, a line nothing could select or delete.
#[test]
fn turning_a_paragraph_leaves_no_underline_behind() {
    // Blue pixels where "Blue"'s underline is drawn: below its baseline, right of "Red ".
    let blue_under_blue = |bytes: std::sync::Arc<Vec<u8>>| {
        let mut renderer = pdfcraft_render::PageRenderer::new(bytes, Default::default());
        let r = renderer.render(pdfcraft_render::RenderRequest { page: 0, scale: 2.0, ..Default::default() });
        assert!(r.error.is_none(), "{:?}", r.error);
        let (w, rgba) = (r.width as usize, r.rgba.clone());
        let mut n = 0;
        for y in (2 * 78)..(2 * 86) {
            for x in (2 * 46)..(2 * 75) {
                let at = (y * w + x) * 4;
                if let Some(px) = rgba.get(at..at + 3)
                    && px[2] > 150
                    && px[0] < 100
                    && px[1] < 100
                {
                    n += 1;
                }
            }
        }
        n
    };
    for choice in ["Vertical, letters upright", "Vertical, turned 90°"] {
        let mut h = harness_with(page_with("BT /F1 12 Tf 1 0 0 rg 20 220 Td (Red ) Tj /F2 12 Tf 0 0 1 rg (Blue) Tj ET"));
        // "Blue" underlined, as Format text does it for a part.
        let range = pdfcraft_engine::RangeStyle {
            range: 4..8,
            family: None,
            resource: None,
            size: None,
            color: None,
            underline: Some(true),
            char_spacing: None,
            scale: None,
            rise: None,
        };
        let text = {
            let app = h.state();
            app.session.get(app.views[0].id).unwrap().text_blocks(0)[0].editor_text.clone()
        };
        let style = pdfcraft_engine::BlockStyle { ranges: vec![range], ..Default::default() };
        h.state_mut().apply_edit(pdfcraft_engine::Edit::EditTextBlock { page: 0, block: 0, text, style });
        h.run_steps(3);
        let id = h.state().views[0].id;
        let before = h.state_mut().session.save_bytes(id).unwrap();
        assert!(blue_under_blue(before) > 20, "underlined first");
        let red = at(&h, 220.0);
        click(&mut h, red, Modifiers::NONE);
        h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Text direction").click();
        h.run_steps(2);
        h.get_by_label(choice).click();
        h.run_steps(5);
        let after = h.state_mut().session.save_bytes(id).unwrap();
        assert_eq!(blue_under_blue(after), 0, "{choice}: the paragraph's underline is gone with it");
    }
}

/// Owner's request (Thai edition): Clear formatting beside the format painter. A selected
/// paragraph of red bold, blue italic and an underlined part comes back black, plain and without
/// its underline, in one undo step; its size stays.
#[test]
fn clear_formatting_makes_a_selected_paragraph_plain() {
    let mut h = harness_with(page_with("BT /F2 12 Tf 1 0 0 rg 20 220 Td (Red ) Tj /F1 12 Tf 0 0 1 rg (Blue) Tj ET"));
    let range = pdfcraft_engine::RangeStyle {
        range: 4..8,
        family: None,
        resource: None,
        size: None,
        color: None,
        underline: Some(true),
        char_spacing: None,
        scale: None,
        rise: None,
    };
    let text = {
        let app = h.state();
        app.session.get(app.views[0].id).unwrap().text_blocks(0)[0].editor_text.clone()
    };
    let style = pdfcraft_engine::BlockStyle { ranges: vec![range], ..Default::default() };
    h.state_mut().apply_edit(pdfcraft_engine::Edit::EditTextBlock { page: 0, block: 0, text, style });
    h.run_steps(3);
    let red = at(&h, 220.0);
    click(&mut h, red, Modifiers::NONE);
    h.get_by_label("Clear formatting").click();
    h.run_steps(5);
    let app = h.state();
    let doc = app.session.get(app.views[0].id).unwrap();
    let blocks = doc.text_blocks(0);
    assert_eq!(blocks.len(), 1, "{:?}", blocks.iter().map(|b| &b.text).collect::<Vec<_>>());
    let b = &blocks[0];
    assert_eq!(b.text.replace(' ', ""), "RedBlue");
    let lines = doc.text_lines(0);
    for l in b.lines.iter().filter_map(|i| lines.get(*i)) {
        assert_eq!(l.color, [0.0; 3], "{:?} black", l.text);
        assert!(!l.bold && !l.italic, "{:?} plain", l.text);
        assert!((l.size - 12.0).abs() < 0.01, "{:?} keeps its size", l.text);
    }
    assert!(!b.underlined, "its underline went");
    assert_eq!(doc.can_undo(), Some("Edit text"));
}

/// Owner's report (Thai edition): line spacing, horizontal scale and character spacing picked in
/// Format text for a selected paragraph did nothing, and lines could only be spread apart. They
/// reach it now, tighter than single and with negative character spacing too.
#[test]
fn spacing_picked_for_a_selected_paragraph_reaches_it() {
    use egui::accesskit::Role;
    let mut h = harness_with(page_with("BT /F1 12 Tf 14.4 TL 20 220 Td (The quick brown fox jumps) Tj T* (over the lazy dog.) Tj ET"));
    let lines = |h: &Harness<'static, PdfCraftApp>| {
        let app = h.state();
        let doc = app.session.get(app.views[0].id).unwrap();
        let blocks = doc.text_blocks(0);
        assert_eq!(blocks.len(), 1, "{:?}", blocks.iter().map(|b| &b.text).collect::<Vec<_>>());
        let all = doc.text_lines(0);
        let mut rects: Vec<[f64; 4]> = blocks[0].lines.iter().filter_map(|i| all.get(*i)).map(|l| l.rect).collect();
        rects.sort_by(|a, b| b[1].total_cmp(&a[1]));
        rects
    };
    let before = lines(&h);
    assert_eq!(before.len(), 2);
    let gap = |r: &[[f64; 4]]| r[0][1] - r[1][1];
    let width = |r: &[[f64; 4]]| r[0][2] - r[0][0];
    assert!((gap(&before) - 14.4).abs() < 0.5, "{before:?}");
    let first = at(&h, 220.0);
    click(&mut h, first, Modifiers::NONE);
    h.get_by_role_and_label(Role::ComboBox, "Line spacing").click();
    h.run_steps(2);
    h.get_by_label("0.8").click();
    h.run_steps(5);
    let tight = lines(&h);
    assert!((gap(&tight) - 9.6).abs() < 0.5, "lines 0.8 apart: {tight:?}");
    let typed = |h: &mut Harness<'static, PdfCraftApp>, label: &str, value: &str| {
        h.get_by_role_and_label(Role::SpinButton, label).click();
        h.run_steps(2);
        h.event(egui::Event::Text(value.into()));
        h.run_steps(1);
        h.key_press(egui::Key::Enter);
        h.run_steps(5);
    };
    typed(&mut h, "Horizontal scale", "80");
    let narrow = lines(&h);
    assert!(width(&narrow) < width(&tight) * 0.9, "scaled to 80 %: {narrow:?} from {tight:?}");
    typed(&mut h, "Character spacing", "-1");
    let closer = lines(&h);
    assert!(width(&closer) < width(&narrow) - 5.0, "letters 1 pt closer: {closer:?} from {narrow:?}");
    let app = h.state();
    assert_eq!(app.session.get(app.views[0].id).unwrap().can_undo(), Some("Edit text"));
}

/// The same for selected text boxes (Thai edition): their line spacing (tighter than single too)
/// and their character spacing, below zero, in every box; they have no scale of their own, so
/// that stays disabled.
#[test]
fn spacing_picked_for_selected_text_boxes_reaches_them() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    let mut h = harness_with(page_with(""));
    for (rect, text) in [
        (
            [20.0, 200.0, 120.0, 240.0],
            "One
Two",
        ),
        (
            [20.0, 120.0, 120.0, 160.0],
            "Three
Four",
        ),
    ] {
        let text = pdfcraft_engine::AddedText { rect, text: text.into(), size: 12.0, ..Default::default() };
        h.state_mut().apply_edit(pdfcraft_engine::Edit::AddText { page: 0, text });
        h.run_steps(3);
    }
    let (one, three) = (at(&h, 228.0), at(&h, 148.0));
    click(&mut h, one, Modifiers::NONE);
    click(&mut h, three, Modifiers::SHIFT);
    let added = |h: &Harness<'static, PdfCraftApp>| {
        let app = h.state();
        app.session
            .get(app.views[0].id)
            .unwrap()
            .added()
            .iter()
            .filter_map(|a| match &a.content {
                pdfcraft_engine::AddedContent::Text(t) => Some(t.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert!(h.query_by_label("2 text boxes").is_some(), "both selected");
    assert!(h.get_by_role_and_label(Role::SpinButton, "Horizontal scale").accesskit_node().is_disabled(), "no scale for added text");
    h.get_by_role_and_label(Role::ComboBox, "Line spacing").click();
    h.run_steps(2);
    h.get_by_label("0.8").click();
    h.run_steps(5);
    assert!(added(&h).iter().all(|t| t.line_spacing == 0.8), "{:?}", added(&h).iter().map(|t| t.line_spacing).collect::<Vec<_>>());
    h.get_by_role_and_label(Role::SpinButton, "Character spacing").click();
    h.run_steps(2);
    h.event(egui::Event::Text("-1".into()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(5);
    let boxes = added(&h);
    assert_eq!(boxes.len(), 2);
    for t in &boxes {
        assert_eq!(t.char_spacing, -1.0, "{:?}", t.text);
        assert_eq!(t.line_spacing, 0.8, "the line spacing stays");
    }
    assert_eq!(
        boxes.iter().map(|t| t.text.as_str()).collect::<Vec<_>>(),
        [
            "One
Two",
            "Three
Four"
        ]
    );
}

/// Clear formatting brings a raised part of a selected paragraph back on the line at the
/// paragraph's size (Thai edition).
#[test]
fn clear_formatting_puts_a_superscript_back_on_the_line() {
    let mut h = harness_with(page_with("BT /F1 12 Tf 20 220 Td (m2 area) Tj ET"));
    let range = pdfcraft_engine::RangeStyle {
        range: 1..2,
        family: None,
        resource: None,
        size: Some(8.0),
        color: None,
        underline: None,
        char_spacing: None,
        scale: None,
        rise: Some(4.0),
    };
    let text = {
        let app = h.state();
        app.session.get(app.views[0].id).unwrap().text_blocks(0)[0].editor_text.clone()
    };
    let style = pdfcraft_engine::BlockStyle { ranges: vec![range], ..Default::default() };
    h.state_mut().apply_edit(pdfcraft_engine::Edit::EditTextBlock { page: 0, block: 0, text, style });
    h.run_steps(3);
    let raised = |h: &Harness<'static, PdfCraftApp>| {
        let app = h.state();
        app.session.get(app.views[0].id).unwrap().text_lines(0).iter().filter(|l| l.rise().abs() > 0.05).count()
    };
    assert_eq!(raised(&h), 1, "raised first");
    let m = at(&h, 220.0);
    click(&mut h, m, Modifiers::NONE);
    h.get_by_label("Clear formatting").click();
    h.run_steps(5);
    assert_eq!(raised(&h), 0, "back on the line");
    let app = h.state();
    let doc = app.session.get(app.views[0].id).unwrap();
    assert_eq!(doc.text_blocks(0).len(), 1);
    assert!(doc.text_lines(0).iter().all(|l| (l.size - 12.0).abs() < 0.01), "at the paragraph's size");
}

/// Clear formatting on a selected text box of several looks (Thai edition): one plain look, black.
#[test]
fn clear_formatting_makes_a_box_of_several_looks_plain() {
    let mut h = harness();
    let part = |chars: std::ops::Range<usize>, color: [f64; 3], bold: bool, underline: bool, rise: f64| pdfcraft_engine::AddedRun {
        chars,
        color,
        size: if rise == 0.0 { 14.0 } else { 9.0 },
        bold,
        italic: false,
        underline,
        family: None,
        rise,
    };
    let text = pdfcraft_engine::AddedText {
        rect: [20.0, 40.0, 180.0, 60.0],
        text: "Pink m2".into(),
        size: 14.0,
        color: [1.0, 0.4, 0.6],
        runs: vec![part(0..4, [1.0, 0.4, 0.6], true, true, 0.0), part(6..7, [0.0, 0.0, 1.0], false, false, 4.0)],
        ..Default::default()
    };
    h.state_mut().apply_edit(pdfcraft_engine::Edit::AddText { page: 0, text });
    h.run_steps(3);
    h.state_mut().views[0].content.selected = Some((0, 0));
    h.run_steps(2);
    h.get_by_label("Clear formatting").click();
    h.run_steps(5);
    let app = h.state();
    let doc = app.session.get(app.views[0].id).unwrap();
    let t = doc
        .added()
        .iter()
        .find_map(|a| match &a.content {
            pdfcraft_engine::AddedContent::Text(t) => Some(t.clone()),
            _ => None,
        })
        .expect("the box");
    assert_eq!(t.text, "Pink m2");
    assert!(t.runs.is_empty(), "one look: {:?}", t.runs);
    assert_eq!((t.color, t.bold, t.italic, t.underline), ([0.0; 3], false, false, false));
    assert_eq!(t.size, 14.0, "its size stays");
}

/// Owner's report (Thai edition): a text box made wider than its text didn't fit back to it on a
/// double click on its edge's grip, as a paragraph's box does. It does now, keeping its left edge.
#[test]
fn a_double_click_on_a_text_boxs_grip_fits_it_to_its_text() {
    let mut h = harness();
    let text = pdfcraft_engine::AddedText { rect: [20.0, 270.0, 190.0, 290.0], text: "Hi".into(), size: 14.0, ..Default::default() };
    h.state_mut().apply_edit(pdfcraft_engine::Edit::AddText { page: 0, text });
    h.run_steps(3);
    h.state_mut().views[0].content.selected = Some((0, 0));
    h.run_steps(2);
    let r = h.state().views[0].page_screen_rect(0).expect("on screen");
    // The grip in the middle of the box's right edge.
    let grip = egui::pos2(r.left() + 190.0 / 200.0 * r.width(), r.top() + (300.0 - 281.6) / 300.0 * r.height());
    h.run_steps(60);
    h.hover_at(grip);
    h.run_steps(2);
    let start = h.ctx.input(|i| i.time) + 1.0;
    for (k, pressed) in [true, false, true, false].into_iter().enumerate() {
        let input = h.input_mut();
        input.time = Some(start + 0.03 * (k + 1) as f64);
        input.events.push(egui::Event::PointerButton { pos: grip, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.step();
    }
    h.run_steps(4);
    let app = h.state();
    let doc = app.session.get(app.views[0].id).unwrap();
    let t = doc
        .added()
        .iter()
        .find_map(|a| match &a.content {
            pdfcraft_engine::AddedContent::Text(t) => Some(t.clone()),
            _ => None,
        })
        .unwrap();
    assert!(t.rect[2] - t.rect[0] < 40.0, "fitted to \"Hi\": {:?}", t.rect);
    assert!((t.rect[0] - 20.0).abs() < 0.01, "its left edge kept: {:?}", t.rect);
    assert_eq!(t.text, "Hi");
}

/// Thai edition: Ctrl+A in Edit text & images selects every paragraph of the page, and Format
/// text's Bold then makes them all bold in one step.
#[test]
fn ctrl_a_selects_every_paragraph_and_bold_formats_them_all() {
    let mut h = harness();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(3);
    h.get_by_label("3 objects selected");
    h.get_by_label("Bold").click();
    h.run_steps(5);
    let all = looks(&h);
    for name in ["Alpha", "Bravo", "Charlie"] {
        assert_eq!(look(&all, name).0, "Helvetica-Bold", "{all:?}");
    }
    assert_eq!(h.state().session.get(h.state().views[0].id).unwrap().can_undo(), Some("Edit text"), "one step");
}

/// Owner's report (Thai edition): a colour only took when the pointer had rested on it long enough
/// for the preview to show. A hand still moving as it clicks slid a few points between press and
/// release, which egui counts as a drag, not a click, so the swatch did nothing.
#[test]
fn a_colour_clicked_while_the_pointer_still_moves_is_picked() {
    let _gpu = crate::gpu();
    let mut h = harness();
    let alpha = at(&h, 280.0);
    click(&mut h, alpha, Modifiers::NONE);
    h.get_by_label("Colour").click();
    h.run_steps(2);
    let red = h.get_all_by_label("Red").last().unwrap().rect();
    let (from, to) = (red.center() - egui::vec2(8.0, 0.0), red.center() + egui::vec2(8.0, 0.0));
    h.event(egui::Event::PointerMoved(from));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.event(egui::Event::PointerMoved(to));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(4);
    let app = h.state();
    let doc = app.session.get(app.views[0].id).unwrap();
    let alpha = doc.text_lines(0).into_iter().find(|l| l.text == "Alpha").unwrap();
    assert!(alpha.color[0] > 0.5 && alpha.color[1] < 0.5, "the paragraph turned red: {:?}", alpha.color);
}

/// Owner's report (Thai edition): a row's last word ran just past its line, and the scale or
/// spacing that fitted it couldn't be set: a drag moved too far and the lists hold round values.
/// Each field's arrows step it by 1 % or 0.1 pt a click, from where the last click left it.
#[test]
fn the_scale_and_spacing_arrows_step_a_selected_paragraph_finely() {
    use egui::accesskit::Role;
    let mut h = harness_with(page_with("BT /F1 12 Tf 20 220 Td (The quick brown fox jumps) Tj ET"));
    let width = |h: &Harness<'static, PdfCraftApp>| {
        let app = h.state();
        let doc = app.session.get(app.views[0].id).unwrap();
        let all = doc.text_lines(0);
        assert_eq!(all.len(), 1, "one row: {:?}", all.iter().map(|l| &l.text).collect::<Vec<_>>());
        all[0].rect[2] - all[0].rect[0]
    };
    let shown = |h: &Harness<'static, PdfCraftApp>, label: &str| {
        egui_kittest::kittest::NodeT::accesskit_node(&h.get_by_role_and_label(Role::SpinButton, label)).numeric_value()
    };
    let before = width(&h);
    let row = at(&h, 220.0);
    click(&mut h, row, Modifiers::NONE);
    let step = |h: &mut Harness<'static, PdfCraftApp>, label: &str, which: usize| {
        h.get_all_by_label(label).nth(which).unwrap().click();
        h.run_steps(5);
    };
    for n in 1..=2 {
        step(&mut h, "Decrease", 0);
        let scaled = width(&h);
        let want = 1.0 - 0.01 * f64::from(n);
        assert!((scaled / before - want).abs() < 0.002, "{want} as wide: {scaled} from {before}");
        assert_eq!(shown(&h, "Horizontal scale"), Some(100.0 - f64::from(n)));
    }
    let scaled = width(&h);
    step(&mut h, "Decrease", 1);
    let spaced = width(&h);
    // 25 letters, 0.1 pt closer each (the last one's spacing past the text, or not).
    assert!((scaled - spaced - 2.45).abs() < 0.2, "0.1 pt closer: {spaced} from {scaled}");
    assert_eq!(shown(&h, "Character spacing"), Some(-0.1));
}

/// Owner's request (Thai edition): the wheel over the scale or spacing field steps it, as over
/// the font size, a notch a step.
#[test]
fn the_wheel_over_the_scale_field_steps_a_selected_paragraph() {
    use egui::accesskit::Role;
    let mut h = harness_with(page_with("BT /F1 12 Tf 20 220 Td (The quick brown fox jumps) Tj ET"));
    let width = |h: &Harness<'static, PdfCraftApp>| {
        let app = h.state();
        let doc = app.session.get(app.views[0].id).unwrap();
        let all = doc.text_lines(0);
        assert_eq!(all.len(), 1);
        all[0].rect[2] - all[0].rect[0]
    };
    let before = width(&h);
    let row = at(&h, 220.0);
    click(&mut h, row, Modifiers::NONE);
    let field = h.get_by_role_and_label(Role::SpinButton, "Horizontal scale").rect().center();
    h.hover_at(field);
    h.run_steps(2);
    // One notch, then two at once (a quick turn comes as one event of two lines).
    for lines in [1.0, 2.0] {
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, -lines),
            modifiers: Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        });
        h.run_steps(3);
    }
    let shown = egui_kittest::kittest::NodeT::accesskit_node(&h.get_by_role_and_label(Role::SpinButton, "Horizontal scale")).numeric_value();
    assert_eq!(shown, Some(97.0));
    let scaled = width(&h);
    assert!((scaled / before - 0.97).abs() < 0.002, "97 % as wide: {scaled} from {before}");
}

/// Thai edition: a paragraph edited in the app pushes the one below it down as it gets taller and
/// brings it back as it gets shorter; with a rule in the way and no room above it, nothing moves
/// and the app says so.
#[test]
fn a_paragraph_made_taller_in_the_app_pushes_the_one_below() {
    let base = |h: &Harness<'static, PdfCraftApp>, start: &str| {
        let app = h.state();
        let doc = app.session.get(app.views[0].id).unwrap();
        doc.text_lines(0).iter().find(|l| l.text.starts_with(start)).map(|l| l.rect[1]).unwrap()
    };
    let edit = |h: &mut Harness<'static, PdfCraftApp>, text: &str| {
        let style = pdfcraft_engine::BlockStyle { width: Some(120.0), ..Default::default() };
        h.state_mut().apply_edit(pdfcraft_engine::Edit::EditTextBlock { page: 0, block: 0, text: text.into(), style });
        h.run_steps(2);
    };
    let long = "Alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu";
    let mut h = harness_with(page_with(
        "/P BMC BT /F1 12 Tf 20 260 Td (Alpha beta gamma) Tj ET EMC\n/P BMC BT /F1 12 Tf 20 230 Td (Second paragraph) Tj ET EMC",
    ));
    let start = base(&h, "Second");
    edit(&mut h, long);
    assert!(base(&h, "Second") < start - 30.0, "pushed down: {start} → {}", base(&h, "Second"));
    edit(&mut h, "Alpha beta gamma");
    assert!((base(&h, "Second") - start).abs() < 0.01, "back: {start} → {}", base(&h, "Second"));

    let mut h = harness_with(page_with(
        "/P BMC BT /F1 12 Tf 20 260 Td (Alpha beta gamma) Tj ET EMC\n/P BMC BT /F1 12 Tf 20 230 Td (Second paragraph) Tj ET EMC\n20 222 m 180 222 l S",
    ));
    let start = base(&h, "Second");
    edit(&mut h, long);
    assert!((base(&h, "Second") - start).abs() < 0.01, "a rule right under it: nothing moves");
    let toast = h.state().toast.clone().map(|t| t.0).unwrap_or_default();
    assert!(toast.contains("couldn't move down"), "{toast}");
}
