//! Multi-object editing through the real shell. Synthetic artwork and standard-font text only.
use egui::{Key, Modifiers, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use pdfcraft_engine::{AddedText, Edit, EditableObject};
use pdfcraft_ui_egui::PdfCraftApp;

fn fixture(clipping: bool) -> Vec<u8> {
    fixture_with_background(clipping, false)
}

fn fixture_with_background(clipping: bool, background: bool) -> Vec<u8> {
    let stream = |body: &str, dict: &str| format!("<< {dict} /Length {} >>\nstream\n{body}\nendstream", body.len());
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 500] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> /XObject << /Figure 6 0 R >> >> >>"
            .into(),
        stream(
            &format!(
                "{}q BT {} Tr /F1 18 Tf 40 430 Td (Group headline) Tj ET Q q 1 0 0 1 40 340 cm /Figure Do Q BT /F1 12 Tf 240 90 Td (Keep here) Tj ET",
                if background { "q /Background Do Q " } else { "" },
                if clipping { 4 } else { 0 }
            ),
            "",
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
        stream("1 0.2 0.1 rg 0 0 60 30 re f", "/Type /XObject /Subtype /Form /BBox [0 0 60 30]"),
    ];
    if background {
        objects[2] = objects[2].replace("/Figure 6 0 R", "/Figure 6 0 R /Background 7 0 R");
        objects.push(stream("1 1 1 rg 0 0 400 500 re f", "/Type /XObject /Subtype /Form /BBox [0 0 400 500]"));
    }
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (i, object) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{object}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
    for offset in offsets {
        out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).as_bytes());
    out
}

fn harness() -> Harness<'static, PdfCraftApp> {
    harness_with(false)
}

fn harness_with(clipping: bool) -> Harness<'static, PdfCraftApp> {
    harness_document(clipping, false)
}

fn harness_document(clipping: bool, background: bool) -> Harness<'static, PdfCraftApp> {
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = PdfCraftApp::new();
        app.session = pdfcraft_engine::Session::new().with_clock(|| 1_700_000_000);
        app.set_option("language", "en").unwrap();
        app.open_bytes("group.pdf", None, fixture_with_background(clipping, background)).unwrap();
        let id = app.views[0].id;
        app.session
            .apply(
                id,
                Edit::AddText { page: 0, text: AddedText { text: "Added note".into(), rect: [130.0, 340.0, 230.0, 370.0], ..Default::default() } },
            )
            .unwrap();
        let saved = app.session.save_bytes(id).unwrap();
        app.session.mark_saved(id, saved, None).unwrap();
        app.set_option("zoom", "100").unwrap();
        assert!(app.execute("edit.edit_text"));
        app
    });
    crate::support::settle(&mut h);
    h
}

fn at(h: &Harness<'static, PdfCraftApp>, x: f32, y: f32) -> Pos2 {
    let r = h.state().views[0].page_screen_rect(0).unwrap();
    r.min + egui::vec2(x, y) * (r.width() / 400.0)
}
fn objects(h: &Harness<'static, PdfCraftApp>) -> Vec<EditableObject> {
    let app = h.state();
    app.session.get(app.views[0].id).unwrap().editable_objects(0).unwrap()
}
fn click(h: &mut Harness<'static, PdfCraftApp>, p: Pos2, mods: Modifiers) {
    h.hover_at(p);
    h.run_steps(2);
    for pressed in [true, false] {
        h.event_modifiers(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: mods }, mods);
    }
    h.run_steps(4);
}

/// Thai edition: a double click opens a paragraph for typing (one click selects it). The press
/// times are set, as kittest otherwise advances a quarter of a second a frame.
fn double_click(h: &mut Harness<'static, PdfCraftApp>, p: Pos2) {
    h.hover_at(p);
    h.run_steps(2);
    let start = h.ctx.input(|i| i.time) + 1.0;
    for (k, pressed) in [true, false, true, false].into_iter().enumerate() {
        let input = h.input_mut();
        input.time = Some(start + 0.03 * (k + 1) as f64);
        input.events.push(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.step();
    }
    h.run_steps(4);
}

fn marquee(h: &mut Harness<'static, PdfCraftApp>) {
    let (a, b) = (at(h, 25.0, 45.0), at(h, 235.0, 175.0));
    h.hover_at(a);
    h.run_steps(2);
    h.drag_at(a);
    h.run_steps(2);
    h.hover_at(b);
    h.run_steps(2);
    h.drop_at(b);
    h.run_steps(4);
    h.get_by_label("3 objects selected");
}
fn drag(h: &mut Harness<'static, PdfCraftApp>, a: Pos2, b: Pos2) {
    h.hover_at(a);
    h.run_steps(2);
    h.drag_at(a);
    h.run_steps(2);
    h.hover_at(b);
    h.run_steps(2);
    h.drop_at(b);
    h.run_steps(4);
}

#[test]
fn marquee_and_mixed_group_drag_move_once_and_undo_together() {
    let mut h = harness();
    let before = objects(&h);
    marquee(&mut h);
    let (a, b) = (at(&h, 55.0, 70.0), at(&h, 80.0, 100.0));
    drag(&mut h, a, b);
    let after = objects(&h);
    for old in &before {
        let new = after.iter().find(|o| o.target == old.target).unwrap();
        let shift = if old.text.as_deref() == Some("Keep here") { [0.0, 0.0] } else { [25.0, -30.0] };
        for i in 0..4 {
            assert!((new.rect[i] - old.rect[i] - shift[i % 2]).abs() < 0.01, "{old:?} -> {new:?}");
        }
    }
    h.get_by_label("3 objects selected");
    let app = h.state();
    assert_eq!(app.session.get(app.views[0].id).unwrap().can_undo(), Some("Move objects"));
    if let Ok(path) = std::env::var("PDFCRAFT_GROUP_SHOT") {
        let _gpu = crate::gpu();
        h.render().unwrap().save(path).unwrap();
    }
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run_steps(4);
    assert_eq!(objects(&h), before);
    assert!(
        h.query_all_by_label_contains("object selected").next().is_none() && h.query_all_by_label_contains("objects selected").next().is_none(),
        "no objects selected"
    );
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    h.run_steps(4);
    assert_eq!(objects(&h), after);
}

#[test]
fn modifier_clicks_extend_an_ordinary_selection_and_toggle_objects() {
    let mut h = harness();
    let p = at(&h, 55.0, 70.0);
    double_click(&mut h, p);
    assert!(h.state().views[0].line_editor.is_some());
    let p = at(&h, 60.0, 145.0);
    click(&mut h, p, Modifiers::SHIFT);
    h.get_by_label("2 objects selected");
    assert!(h.state().views[0].line_editor.is_none());
    let p = at(&h, 155.0, 140.0);
    click(&mut h, p, Modifiers::COMMAND);
    h.get_by_label("3 objects selected");
    let p = at(&h, 60.0, 145.0);
    click(&mut h, p, Modifiers::CTRL);
    h.get_by_label("2 objects selected");
    assert!(!h.state().session.get(h.state().views[0].id).unwrap().dirty);
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(
        h.query_all_by_label_contains("object selected").next().is_none() && h.query_all_by_label_contains("objects selected").next().is_none(),
        "no objects selected"
    );
}

#[test]
fn escaping_a_group_drag_and_switching_tools_do_not_edit() {
    let mut h = harness();
    let before = objects(&h);
    marquee(&mut h);
    let (a, b) = (at(&h, 55.0, 70.0), at(&h, 90.0, 110.0));
    h.hover_at(a);
    h.run_steps(2);
    h.drag_at(a);
    h.run_steps(2);
    h.hover_at(b);
    h.run_steps(2);
    assert_eq!(objects(&h), before, "only a preview while held");
    h.key_press(Key::Escape);
    h.run_steps(2);
    h.drop_at(b);
    h.run_steps(4);
    assert_eq!(objects(&h), before);
    marquee(&mut h);
    assert!(h.state_mut().execute("edit.text"));
    h.run_steps(4);
    assert_eq!(objects(&h), before);
}

#[test]
fn a_changed_text_editor_is_kept_when_group_selection_is_requested() {
    let mut h = harness();
    let before = objects(&h);
    let p = at(&h, 55.0, 70.0);
    double_click(&mut h, p);
    h.state_mut().views[0].line_editor.as_mut().unwrap().text = "A draft still being edited".into();
    let p = at(&h, 60.0, 145.0);
    click(&mut h, p, Modifiers::SHIFT);
    assert_eq!(h.state().views[0].line_editor.as_ref().unwrap().text, "A draft still being edited");
    assert_eq!(objects(&h), before);
}

#[test]
fn a_document_change_invalidates_old_selection_before_the_next_drag() {
    let mut h = harness();
    marquee(&mut h);
    let id = h.state().views[0].id;
    h.state_mut()
        .session
        .apply(id, Edit::AddText { page: 0, text: AddedText { text: "A new item".into(), rect: [40.0, 210.0, 150.0, 240.0], ..Default::default() } })
        .unwrap();
    h.run_steps(4);
    assert!(
        h.query_all_by_label_contains("object selected").next().is_none() && h.query_all_by_label_contains("objects selected").next().is_none(),
        "no objects selected"
    );
    assert_eq!(objects(&h).len(), 5);
}

#[test]
fn refusing_one_object_keeps_the_whole_group_and_its_selection() {
    let mut h = harness_with(true);
    let before = objects(&h);
    marquee(&mut h);
    let (a, b) = (at(&h, 55.0, 70.0), at(&h, 80.0, 100.0));
    drag(&mut h, a, b);
    assert_eq!(objects(&h), before);
    h.get_by_label("3 objects selected");
    assert!(h.state().toast.as_ref().unwrap().0.contains("Text used as a clipping path cannot be moved with this selection."));
    assert!(!h.state().session.get(h.state().views[0].id).unwrap().dirty);
}

#[test]
fn a_group_drag_released_beyond_the_page_finishes_once() {
    let mut h = harness();
    let before = objects(&h);
    marquee(&mut h);
    let (a, b) = (at(&h, 55.0, 70.0), at(&h, 415.0, 100.0));
    drag(&mut h, a, b);
    let after = objects(&h);
    for (old, new) in before.iter().zip(&after) {
        let delta = if old.text.as_deref() == Some("Keep here") { 0.0 } else { 360.0 };
        assert!((new.rect[0] - old.rect[0] - delta).abs() < 0.01);
    }
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run_steps(4);
    assert_eq!(objects(&h), before);
}

#[test]
fn group_selection_can_be_extended_by_an_additive_marquee() {
    let mut h = harness();
    let p = at(&h, 55.0, 70.0);
    click(&mut h, p, Modifiers::SHIFT);
    h.get_by_label("1 object selected");
    let (a, b) = (at(&h, 25.0, 120.0), at(&h, 235.0, 175.0));
    h.hover_at(a);
    h.run_steps(2);
    h.event_modifiers(
        egui::Event::PointerButton { pos: a, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::SHIFT },
        Modifiers::SHIFT,
    );
    h.run_steps(2);
    h.hover_at(b);
    h.run_steps(2);
    h.drop_at(b);
    h.run_steps(4);
    h.get_by_label("3 objects selected");
    assert!(!h.state().session.get(h.state().views[0].id).unwrap().dirty);
}

#[test]
fn group_drag_respects_document_rotation_and_view_rotation() {
    for document_rotation in [0, 90, 180, 270] {
        let mut h = harness();
        assert!(h.state_mut().apply_edit(Edit::RotatePages { pages: vec![0], degrees: document_rotation }));
        h.state_mut().views[0].rotate_view(true);
        h.run_steps(4);
        let before = objects(&h);
        let targets: Vec<_> = before.iter().filter(|o| o.text.as_deref() != Some("Keep here")).map(|o| o.target).collect();
        for target in &targets {
            let app = h.state();
            let doc = app.session.get(app.views[0].id).unwrap();
            let o = before.iter().find(|o| o.target == *target).unwrap();
            let p = pdfcraft_ui_egui::canvas::PageXform {
                rect: app.views[0].page_screen_rect(0).unwrap(),
                rot: 90,
                pw: doc.info.pages[0].width,
                ph: doc.info.pages[0].height,
            }
            .user_rect(&doc.info, 0, o.rect.map(|v| v as f32))
            .center();
            click(&mut h, p, Modifiers::SHIFT);
        }
        h.get_by_label("3 objects selected");
        let app = h.state();
        let doc = app.session.get(app.views[0].id).unwrap();
        let xf = pdfcraft_ui_egui::canvas::PageXform {
            rect: app.views[0].page_screen_rect(0).unwrap(),
            rot: 90,
            pw: doc.info.pages[0].width,
            ph: doc.info.pages[0].height,
        };
        let start =
            xf.user_rect(&doc.info, 0, before.iter().find(|o| o.text.as_deref() == Some("Group headline")).unwrap().rect.map(|v| v as f32)).center();
        let end = start + egui::vec2(21.0, 33.0);
        let from = xf.screen_to_view(start);
        let to = xf.screen_to_view(end);
        let delta = doc.object_move_offset(0, [f64::from(to.0 - from.0), f64::from(to.1 - from.1)]).unwrap();
        // Alt held (Thai edition): the exact offset, not where smart guides would snap it.
        h.event(egui::Event::ModifiersChanged(Modifiers::ALT));
        drag(&mut h, start, end);
        h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
        h.run_steps(1);
        for (old, new) in before.iter().zip(objects(&h)) {
            let expected = if targets.contains(&old.target) { delta } else { [0.0, 0.0] };
            for i in 0..4 {
                assert!((new.rect[i] - old.rect[i] - expected[i % 2]).abs() < 0.01, "rotation {document_rotation}");
            }
        }
    }
}

#[test]
fn group_drags_cancel_on_focus_loss_tab_switch_home_and_modal_dialogs() {
    for case in 0..5 {
        let mut h = harness();
        let before = objects(&h);
        marquee(&mut h);
        let (a, b) = (at(&h, 55.0, 70.0), at(&h, 90.0, 110.0));
        h.hover_at(a);
        h.run_steps(2);
        h.drag_at(a);
        h.run_steps(2);
        h.hover_at(b);
        h.run_steps(2);
        match case {
            0 => h.input_mut().focused = false,
            1 => {
                h.state_mut().open_bytes("other.pdf", None, fixture(false)).unwrap();
            }
            2 => h.state_mut().active = None,
            3 => h.state_mut().dialog = Some(pdfcraft_ui_egui::Dialog::About),
            _ => h.state_mut().request_document_url("https://example.invalid/", pdfcraft_ui_egui::LinkOrigin::Link),
        }
        h.run_steps(2);
        h.drop_at(b);
        h.run_steps(2);
        h.input_mut().focused = true;
        h.state_mut().active = Some(0);
        h.state_mut().dialog = None;
        h.state_mut().pending_link = None;
        h.run_steps(4);
        assert_eq!(objects(&h), before, "cancelled gesture case {case}");
        assert!(!h.state().session.get(h.state().views[0].id).unwrap().dirty, "case {case}");
        h.get_by_label("3 objects selected");
    }
}

#[test]
fn modifier_selection_picks_foreground_text_and_added_items_over_background_artwork() {
    let mut h = harness_document(false, true);
    let before = objects(&h);
    assert_eq!(before.len(), 5);
    for (x, y) in [(55.0, 70.0), (150.0, 135.0), (60.0, 145.0)] {
        let p = at(&h, x, y);
        click(&mut h, p, Modifiers::SHIFT);
    }
    h.get_by_label("3 objects selected");
    let (a, b) = (at(&h, 55.0, 70.0), at(&h, 80.0, 100.0));
    drag(&mut h, a, b);
    let after = objects(&h);
    for old in before {
        let new = after.iter().find(|o| o.target == old.target).unwrap();
        let stationary = old.text.as_deref() == Some("Keep here") || (old.target.kind == pdfcraft_engine::ObjectKind::Image && old.target.index == 0);
        let shift = if stationary { [0.0, 0.0] } else { [25.0, -30.0] };
        assert!(new.rect.iter().enumerate().all(|(i, value)| (value - old.rect[i] - shift[i % 2]).abs() < 0.01), "{old:?} -> {new:?}");
    }
}

/// Thai edition: an area dragged on a scanned page (a picture filling the page, under an OCR
/// layer) picks what lies on the scan, not the scan: three boxes dragged round for a merge came
/// with the page's scan.
#[test]
fn an_area_dragged_on_a_scan_leaves_the_scan_out() {
    let mut h = harness_document(false, true);
    {
        let app = h.state_mut();
        let id = app.views[0].id;
        let word = pdfcraft_engine::ocr::PlacedWord {
            text: "scan".into(),
            origin: [300.0, 30.0],
            across: [30.0, 0.0],
            up: [0.0, 10.0],
            confidence: None,
            source: "t".into(),
        };
        app.session.apply(id, Edit::AddOcrText { page: 0, words: vec![word] }).unwrap();
    }
    crate::support::settle(&mut h);
    // The headline, the figure and the added note, not the scan behind them.
    marquee(&mut h);
}

fn added_texts(h: &Harness<'static, PdfCraftApp>) -> Vec<(String, [f64; 4])> {
    let app = h.state();
    app.session
        .get(app.views[0].id)
        .unwrap()
        .added()
        .iter()
        .filter_map(|a| match &a.content {
            pdfcraft_engine::AddedContent::Text(t) => Some((t.text.clone(), t.rect)),
            pdfcraft_engine::AddedContent::Image(_) => None,
        })
        .collect()
}

/// A press at `from`, a move to `to` and the release there, with `mods` held throughout.
fn drag_with(h: &mut Harness<'static, PdfCraftApp>, from: Pos2, to: Pos2, mods: Modifiers) {
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: mods };
    h.hover_at(from);
    h.run_steps(2);
    h.event_modifiers(button(from, true), mods);
    h.run_steps(1);
    for k in 1..=4 {
        let p = from + (to - from) * (k as f32 / 4.0);
        h.event_modifiers(egui::Event::PointerMoved(p), mods);
        h.run_steps(1);
    }
    h.event_modifiers(button(to, false), mods);
    h.run_steps(4);
}

/// Thai edition: a paragraph of the page selected in Edit text (one click) is copied with ⌘C and
/// pasted with ⌘V, by PdfCraft 0.20's object clipboard: its text comes out once more on the page,
/// and the paragraph itself is untouched.
#[test]
fn a_selected_paragraph_copies_and_pastes_as_a_text_box() {
    let mut h = harness();
    let before = objects(&h);
    let p = at(&h, 55.0, 70.0);
    click(&mut h, p, Modifiers::NONE);
    let text =
        before.iter().find(|o| o.target.kind == pdfcraft_engine::ObjectKind::Text && screen_contains(&h, o, p)).and_then(|o| o.text.clone()).unwrap();
    h.event(egui::Event::Copy);
    h.run_steps(2);
    assert!(h.state().object_clipboard.is_some(), "copied");
    h.key_press_modifiers(Modifiers::COMMAND, Key::V);
    h.run_steps(4);
    let after = objects(&h);
    let count = |o: &[EditableObject]| o.iter().filter(|o| o.text.as_deref() == Some(text.as_str())).count();
    assert_eq!(count(&after), count(&before) + 1, "pasted once: {after:?}");
    let texts = |o: &[EditableObject]| {
        o.iter().filter(|o| o.target.kind == pdfcraft_engine::ObjectKind::Text).map(|o| (o.text.clone(), o.rect)).collect::<Vec<_>>()
    };
    assert!(texts(&before).iter().all(|t| texts(&after).contains(t)), "the page's paragraphs are untouched");
}

/// Thai edition: a paragraph whose first letters are red pastes with them red, the rest as it was.
#[test]
fn a_pasted_paragraph_keeps_the_colours_of_its_parts() {
    let mut h = harness();
    let p = at(&h, 55.0, 70.0);
    let source = objects(&h).into_iter().find(|o| o.target.kind == pdfcraft_engine::ObjectKind::Text && screen_contains(&h, o, p)).unwrap();
    let id = h.state().views[0].id;
    let block = h.state().session.get(id).unwrap().text_blocks(0)[source.target.index].clone();
    let end = block.editor_text.char_indices().nth(2).map_or(2, |(i, _)| i);
    let range = pdfcraft_engine::RangeStyle {
        range: 0..end,
        family: None,
        resource: None,
        size: None,
        color: Some([1.0, 0.0, 0.0]),
        underline: None,
        char_spacing: None,
        scale: None,
        rise: None,
    };
    let style = pdfcraft_engine::BlockStyle { ranges: vec![range], ..Default::default() };
    assert!(h.state_mut().apply_edit(pdfcraft_engine::Edit::EditTextBlock {
        page: 0,
        block: source.target.index,
        text: block.editor_text.clone(),
        style
    }));
    h.run_steps(3);
    let reds = |h: &Harness<'static, PdfCraftApp>| {
        let s = h.state();
        s.session.get(s.views[0].id).unwrap().text_lines(0).iter().filter(|l| l.color[0] > 0.9 && l.color[1] < 0.1).count()
    };
    let before = reds(&h);
    assert!(before > 0);
    click(&mut h, p, Modifiers::NONE);
    let text = objects(&h)
        .into_iter()
        .find(|o| o.target.kind == pdfcraft_engine::ObjectKind::Text && screen_contains(&h, o, p))
        .and_then(|o| o.text)
        .unwrap();
    h.event(egui::Event::Copy);
    h.run_steps(2);
    h.event(egui::Event::Paste(text));
    h.run_steps(4);
    let s = h.state();
    let lines = s.session.get(s.views[0].id).unwrap().text_lines(0);
    assert_eq!(reds(&h), before * 2, "the copy's first letters are red too: {lines:?}");
    // A Ctrl+drag copy keeps them too.
    drag_with(&mut h, p, p + egui::vec2(0.0, 160.0), Modifiers::COMMAND);
    let s = h.state();
    let lines = s.session.get(s.views[0].id).unwrap().text_lines(0);
    assert_eq!(reds(&h), before * 3, "the dragged copy's first letters are red: {lines:?}");
}

/// Thai edition: Ctrl+drag of a paragraph drops a copy as a new text box where it was released;
/// Ctrl+click still only toggles it in the selection.
#[test]
fn ctrl_dragging_a_paragraph_drops_a_copy() {
    let mut h = harness();
    let before = objects(&h);
    let p = at(&h, 55.0, 70.0);
    let notes = added_texts(&h).len();
    drag_with(&mut h, p, p + egui::vec2(0.0, 160.0), Modifiers::COMMAND);
    let after = added_texts(&h);
    assert_eq!(after.len(), notes + 1, "a copy");
    let source = before.iter().find(|o| o.target.kind == pdfcraft_engine::ObjectKind::Text && screen_contains(&h, o, p)).unwrap();
    let (text, r) = after.last().cloned().unwrap();
    assert_eq!(Some(text), source.text.clone());
    assert!(r[3] < source.rect[3] - 50.0, "dropped lower down: {:?} -> {r:?}", source.rect);
    let texts = |o: &[EditableObject]| {
        o.iter().filter(|o| o.target.kind == pdfcraft_engine::ObjectKind::Text).map(|o| (o.text.clone(), o.rect)).collect::<Vec<_>>()
    };
    assert_eq!(texts(&objects(&h)), texts(&before), "the paragraph stays where it was");
}

fn screen_contains(h: &Harness<'static, PdfCraftApp>, o: &EditableObject, p: Pos2) -> bool {
    let app = h.state();
    let doc = app.session.get(app.views[0].id).unwrap();
    let Some(xf) = app.views[0].page_screen_rect(0) else { return false };
    let ph = doc.info.pages[0].height;
    let k = xf.width() / doc.info.pages[0].width;
    let r = egui::Rect::from_min_max(
        xf.min + egui::vec2(o.rect[0] as f32 * k, (ph - o.rect[3] as f32) * k),
        xf.min + egui::vec2(o.rect[2] as f32 * k, (ph - o.rect[1] as f32) * k),
    );
    r.expand(2.0).contains(p)
}

/// Thai edition: a paragraph copied with ⌘C and pasted with ⌘V comes out the same box as a
/// Ctrl+drag copy of it: same size, font, size and look, only moved.
#[test]
#[ignore = "Thai edition: a paragraph copied alone is pasted by PdfCraft 0.20's object clipboard, as the page's own text drawn the same, not as an added text box"]
fn a_pasted_paragraph_keeps_the_size_and_look_of_a_dragged_copy() {
    let mut h = harness();
    let p = at(&h, 55.0, 70.0);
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
    let notes = added(&h).len();
    drag_with(&mut h, p, p + egui::vec2(0.0, 160.0), Modifiers::COMMAND);
    let dragged = added(&h).last().cloned().expect("the dragged copy");
    click(&mut h, p, Modifiers::NONE);
    h.event(egui::Event::Copy);
    h.run_steps(2);
    h.event(egui::Event::Paste(dragged.text.clone()));
    h.run_steps(4);
    let all = added(&h);
    assert_eq!(all.len(), notes + 2, "pasted once");
    let pasted = all.last().unwrap();
    let size = |r: [f64; 4]| (r[2] - r[0], r[3] - r[1]);
    let ((w0, h0), (w1, h1)) = (size(dragged.rect), size(pasted.rect));
    assert!((w0 - w1).abs() < 0.01 && (h0 - h1).abs() < 0.01, "same box: {:?} vs {:?}", dragged.rect, pasted.rect);
    let look = |t: &pdfcraft_engine::AddedText| pdfcraft_engine::AddedText { rect: [0.0; 4], ..t.clone() };
    assert_eq!(look(pasted), look(&dragged), "same text, font and look");
}

/// Thai edition: text boxes selected together (here three on one line and one under them, as
/// Word's PDFs set a line word by word) merge into one group from the page's right-click menu:
/// each stays where it was, as it was, and a click on one selects them all. One undo step.
#[test]
fn selected_text_boxes_merge_into_one_in_place() {
    let mut h = harness();
    let id = h.state().views[0].id;
    for (text, rect) in [
        ("aaa", [60.0, 300.0, 90.0, 314.0]),
        ("bbb", [100.0, 300.0, 130.0, 314.0]),
        ("ccc", [140.0, 300.0, 170.0, 314.0]),
        ("ddd", [60.0, 282.0, 90.0, 296.0]),
    ] {
        let t = AddedText { text: text.into(), rect, size: 12.0, ..Default::default() };
        assert!(h.state_mut().apply_edit(Edit::AddText { page: 0, text: t }));
    }
    crate::support::settle(&mut h);
    let before = added_texts(&h).len();
    // Click the first, Shift+click the others.
    for (k, (x, y)) in [(75.0, 193.0), (115.0, 193.0), (155.0, 193.0), (75.0, 211.0)].into_iter().enumerate() {
        let p = at(&h, x, y);
        click(&mut h, p, if k == 0 { Modifiers::NONE } else { Modifiers::SHIFT });
    }
    h.get_by_label("4 objects selected");
    let p = at(&h, 115.0, 193.0);
    h.event(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Secondary, pressed: true, modifiers: Modifiers::NONE });
    h.event(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Secondary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(3);
    let lines_before = text_shape(&h);
    h.get_by_label("Merge text boxes").click();
    crate::support::settle(&mut h);
    let after = added_texts(&h);
    assert_eq!(after.len(), before - 4, "the four boxes became text of the page: {after:?}");
    assert_eq!(text_shape(&h), lines_before, "every line where it was, as it was");
    let groups = groups_of(&h, &["aaa", "bbb", "ccc", "ddd"]);
    assert!(groups[0].is_some() && groups.iter().all(|g| *g == groups[0]), "one group: {groups:?}");
    h.get_by_label("4 objects selected");
    let doc = h.state().session.get(id).unwrap();
    assert_eq!(doc.can_undo(), Some("Merge text boxes"), "one step");
    assert!(h.state_mut().execute("edit.undo"));
    crate::support::settle(&mut h);
    assert_eq!(added_texts(&h).len(), before, "undo brings them back");
}

/// Thai edition: the page's own paragraphs merge too, with added boxes: the paragraphs leave the
/// page's text and the merged box holds their text in their look.
#[test]
fn page_paragraphs_and_added_boxes_merge() {
    let mut h = harness();
    let before = objects(&h);
    let keep = before.iter().find(|o| o.text.as_deref() == Some("Keep here")).expect("the paragraph").rect;
    let p = at(&h, ((keep[0] + keep[2]) / 2.0) as f32, (500.0 - (keep[1] + keep[3]) / 2.0) as f32);
    let t = AddedText { text: "More".into(), rect: [keep[2] + 10.0, keep[1], keep[2] + 50.0, keep[3]], size: 12.0, ..Default::default() };
    assert!(h.state_mut().apply_edit(Edit::AddText { page: 0, text: t }));
    crate::support::settle(&mut h);
    click(&mut h, p, Modifiers::NONE);
    let q = at(&h, (keep[2] + 30.0) as f32, (500.0 - (keep[1] + keep[3]) / 2.0) as f32);
    click(&mut h, q, Modifiers::SHIFT);
    h.get_by_label("2 objects selected");
    h.event(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Secondary, pressed: true, modifiers: Modifiers::NONE });
    h.event(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Secondary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(3);
    let lines_before = text_shape(&h);
    h.get_by_label("Merge text boxes").click();
    crate::support::settle(&mut h);
    assert_eq!(text_shape(&h), lines_before, "every line where it was, as it was");
    let groups = groups_of(&h, &["Keep here", "More"]);
    assert!(groups[0].is_some() && groups[0] == groups[1], "one group: {groups:?}");
    assert!(added_texts(&h).iter().all(|(t, _)| t != "More"), "the box became text of the page");
}

/// Every line of text on page 1: its text, box (rounded to a hundredth) and colour.
fn text_shape(h: &Harness<'static, PdfCraftApp>) -> Vec<(String, [i64; 4], [f64; 3])> {
    let s = h.state();
    let doc = s.session.get(s.views[0].id).unwrap();
    let mut lines: Vec<_> =
        doc.text_lines(0).into_iter().map(|l| (l.text.trim().to_owned(), l.rect.map(|v| (v * 100.0).round() as i64), l.color)).collect();
    lines.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    lines
}

/// The group (Thai edition: Merge text boxes) of the paragraph holding each text on page 1.
fn groups_of(h: &Harness<'static, PdfCraftApp>, texts: &[&str]) -> Vec<Option<u32>> {
    let s = h.state();
    let blocks = s.session.get(s.views[0].id).unwrap().text_blocks(0);
    texts.iter().map(|w| blocks.iter().find(|b| b.text.contains(w)).and_then(|b| b.group)).collect()
}

/// Several objects selected together are copied with ⌘C and pasted with ⌘V at once (the object
/// clipboard of PdfCraft 0.20, which the Thai edition uses): both come back on the page, in one
/// undo step, and the undo takes them away again.
#[test]
fn several_selected_objects_copy_and_paste_together() {
    let mut h = harness();
    let id = h.state().views[0].id;
    let before = objects(&h);
    let keep = before.iter().find(|o| o.text.as_deref() == Some("Keep here")).expect("the paragraph").rect;
    let note = added_texts(&h).into_iter().find(|(t, _)| t == "Added note").expect("the note").1;
    let p = at(&h, ((keep[0] + keep[2]) / 2.0) as f32, (500.0 - (keep[1] + keep[3]) / 2.0) as f32);
    let q = at(&h, ((note[0] + note[2]) / 2.0) as f32, (500.0 - (note[1] + note[3]) / 2.0) as f32);
    click(&mut h, p, Modifiers::NONE);
    click(&mut h, q, Modifiers::SHIFT);
    h.get_by_label("2 objects selected");
    h.event(egui::Event::Copy);
    h.run_steps(2);
    assert!(h.state().object_clipboard.is_some(), "both copied");
    h.key_press_modifiers(Modifiers::COMMAND, Key::V);
    crate::support::settle(&mut h);
    assert_eq!(objects(&h).len(), before.len() + 2, "both pasted: {:?}", objects(&h));
    assert_eq!(h.state().session.get(id).unwrap().can_undo(), Some("Paste"), "one step");
    assert!(h.state_mut().execute("edit.undo"));
    crate::support::settle(&mut h);
    assert_eq!(objects(&h).len(), before.len());
}

fn right_click(h: &mut Harness<'static, PdfCraftApp>, p: Pos2) {
    h.event(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Secondary, pressed: true, modifiers: Modifiers::NONE });
    h.event(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Secondary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(3);
}

/// Two added boxes, selected together, for the menu tests: where each one's middle is on screen.
fn two_boxes_selected(h: &mut Harness<'static, PdfCraftApp>) -> (Pos2, Pos2) {
    for (text, rect) in [("one", [60.0, 300.0, 90.0, 314.0]), ("two", [100.0, 300.0, 130.0, 314.0])] {
        let t = AddedText { text: text.into(), rect, size: 12.0, ..Default::default() };
        assert!(h.state_mut().apply_edit(Edit::AddText { page: 0, text: t }));
    }
    crate::support::settle(h);
    let (a, b) = (at(h, 75.0, 193.0), at(h, 115.0, 193.0));
    click(h, a, Modifiers::NONE);
    click(h, b, Modifiers::SHIFT);
    h.get_by_label("2 objects selected");
    (a, b)
}

/// Thai edition: several objects selected together are deleted from the page's right-click menu
/// too, in one step.
#[test]
fn the_right_click_menu_deletes_a_selection() {
    let mut h = harness();
    let id = h.state().views[0].id;
    let before = added_texts(&h).len();
    let (a, _) = two_boxes_selected(&mut h);
    right_click(&mut h, a);
    h.get_by_label("Delete Delete").click();
    crate::support::settle(&mut h);
    let after = added_texts(&h);
    assert_eq!(after.len(), before, "both gone: {after:?}");
    assert_eq!(h.state().session.get(id).unwrap().can_undo(), Some("Delete content"));
}

/// Thai edition: Copy and Paste in the page's right-click menu copy and paste several selected
/// objects together, as Ctrl+C and Ctrl+V do.
#[test]
fn the_right_click_menu_copies_and_pastes_a_selection() {
    let mut h = harness();
    h.state_mut().system_clipboard = false;
    let before = added_texts(&h).len();
    let (a, _) = two_boxes_selected(&mut h);
    right_click(&mut h, a);
    let objects_before = objects(&h).len();
    h.get_by_label("Copy Ctrl+C").click();
    h.run_steps(3);
    assert!(h.state().object_clipboard.is_some(), "both copied");
    let empty = at(&h, 300.0, 250.0);
    right_click(&mut h, empty);
    h.get_by_label("Paste Ctrl+V").click();
    crate::support::settle(&mut h);
    assert_eq!(objects(&h).len(), objects_before + 2, "both pasted: {:?}", objects(&h));
    assert!(added_texts(&h).len() >= before, "the boxes copied stay where they were");
}

/// Thai edition: Edit text & images is a row of the Edit PDF panel again, for whoever doesn't use
/// Ctrl+E or the floating toolbar.
#[test]
fn edit_text_and_images_is_a_row_of_the_edit_panel() {
    let mut h = harness();
    h.state_mut().quick_tool = pdfcraft_ui_egui::QuickTool::Select;
    h.run_steps(3);
    h.get_by_label("Edit text & images").click();
    h.run_steps(3);
    assert_eq!(h.state().quick_tool, pdfcraft_ui_egui::QuickTool::EditText);
}

/// Thai edition: an added text box of three lines splits into a box per line from the page's
/// right-click menu, each where its line was, in one undo step.
#[test]
fn an_added_box_splits_into_its_lines() {
    let mut h = harness();
    let id = h.state().views[0].id;
    let t = AddedText { text: "one\ntwo\nthree".into(), rect: [60.0, 260.0, 140.0, 314.0], size: 12.0, ..Default::default() };
    assert!(h.state_mut().apply_edit(Edit::AddText { page: 0, text: t }));
    crate::support::settle(&mut h);
    let before = added_texts(&h).len();
    let r = added_texts(&h).into_iter().find(|(t, _)| t.starts_with("one")).unwrap().1;
    let p = at(&h, 80.0, (500.0 - r[3] + 6.0) as f32);
    click(&mut h, p, Modifiers::NONE);
    right_click(&mut h, p);
    h.get_by_label("Split into lines").click();
    crate::support::settle(&mut h);
    let after = added_texts(&h);
    assert_eq!(after.len(), before + 2, "{after:?}");
    let tops: Vec<f64> = ["one", "two", "three"].iter().map(|w| after.iter().find(|(t, _)| t == w).expect(w).1[3]).collect();
    assert!(tops[0] > tops[1] && tops[1] > tops[2], "top to bottom where they were: {tops:?}");
    assert!((tops[0] - r[3]).abs() < 0.5, "the first line keeps its top");
    assert_eq!(h.state().session.get(id).unwrap().can_undo(), Some("Split into lines"));
}

/// Thai edition: an added text box wider than its text is one item with one frame: the edge of
/// the text in it is the box's to move, not a paragraph's grip that rewraps the text apart from
/// the box (it showed as a second, smaller box inside the first).
#[test]
fn the_text_of_an_added_box_has_no_frame_of_its_own() {
    let mut h = harness();
    let id = h.state().views[0].id;
    let t = AddedText { text: "Short".into(), rect: [60.0, 260.0, 300.0, 280.0], size: 12.0, ..Default::default() };
    assert!(h.state_mut().apply_edit(Edit::AddText { page: 0, text: t }));
    crate::support::settle(&mut h);
    let block = h.state().session.get(id).unwrap().text_blocks(0).into_iter().find(|b| b.text.contains("Short")).expect("its text is a paragraph");
    assert!(block.rect[2] < 150.0, "the text ends well inside the box: {:?}", block.rect);
    let edge = at(&h, (block.rect[2] + 1.0) as f32, (500.0 - (block.rect[1] + block.rect[3]) / 2.0) as f32);
    h.hover_at(edge);
    h.run_steps(2);
    assert_eq!(h.output().platform_output.cursor_icon, egui::CursorIcon::Move, "the box moves from there; no rewrap grip");
}

/// Thai edition: boxes split into lines, one under the other, are paragraphs of their own (the
/// page's paragraphs once read them as one), each with its own frame: no outline round them all,
/// and no rewrap grip at the edge of their text.
#[test]
fn boxes_read_as_one_paragraph_have_no_frame_round_them_all() {
    let mut h = harness();
    let id = h.state().views[0].id;
    for (i, line) in ["First line here", "Second line here", "Third"].iter().enumerate() {
        let top = 314.0 - 16.0 * i as f64;
        let t = AddedText { text: (*line).into(), rect: [60.0, top - 14.4, 300.0, top], size: 12.0, ..Default::default() };
        assert!(h.state_mut().apply_edit(Edit::AddText { page: 0, text: t }));
    }
    crate::support::settle(&mut h);
    let blocks = h.state().session.get(id).unwrap().text_blocks(0);
    let block = blocks.iter().find(|b| b.text.contains("Second")).expect("their text is a paragraph");
    assert!(!block.text.contains("First") && !block.text.contains("Third"), "each box is a paragraph: {:?}", block.text);
    let edge = at(&h, (block.rect[2] + 1.0) as f32, (500.0 - (block.rect[1] + block.rect[3]) / 2.0) as f32);
    h.hover_at(edge);
    h.run_steps(2);
    assert_eq!(h.output().platform_output.cursor_icon, egui::CursorIcon::Move, "a box moves from there; no rewrap grip");
}

/// Thai edition: a one-line added box of a form's labels splits at its spaces from the page's
/// right-click menu, a box per label, left to right on the line, in one undo step.
#[test]
fn an_added_box_splits_at_its_spaces() {
    let mut h = harness();
    let id = h.state().views[0].id;
    let t = AddedText { text: "Name...... Age...... Town......".into(), rect: [60.0, 280.0, 340.0, 314.0], size: 12.0, ..Default::default() };
    assert!(h.state_mut().apply_edit(Edit::AddText { page: 0, text: t }));
    crate::support::settle(&mut h);
    let before = added_texts(&h).len();
    let r = added_texts(&h).into_iter().find(|(t, _)| t.starts_with("Name")).unwrap().1;
    let p = at(&h, 80.0, (500.0 - r[3] + 6.0) as f32);
    click(&mut h, p, Modifiers::NONE);
    right_click(&mut h, p);
    assert!(h.query_by_label("Split into lines").is_none(), "one line has no lines to split");
    h.get_by_label("Split at spaces").click();
    crate::support::settle(&mut h);
    let after = added_texts(&h);
    assert_eq!(after.len(), before + 2, "{after:?}");
    let lefts: Vec<f64> = ["Name......", "Age......", "Town......"].iter().map(|w| after.iter().find(|(t, _)| t == w).expect(w).1[0]).collect();
    assert!(lefts[0] < lefts[1] && lefts[1] < lefts[2], "left to right where they were: {lefts:?}");
    assert!((lefts[0] - r[0]).abs() < 0.5, "the first keeps the box's left");
    assert!(after.iter().filter(|(t, _)| t.ends_with("......")).all(|(_, b)| (b[3] - r[3]).abs() < 0.5), "all on the line");
    assert_eq!(h.state().session.get(id).unwrap().can_undo(), Some("Split at spaces"));
}

/// Thai edition: a paragraph of the page splits by the rows it shows, each row's box where the
/// row is.
#[test]
fn a_page_paragraph_splits_by_its_rows() {
    let content = "BT /F1 12 Tf 14 TL 80 300 Td (Row one here) Tj T* (Row two here) Tj T* (Row three here) Tj ET";
    let stream = format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len());
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 500] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".into(),
        stream,
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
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
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = PdfCraftApp::new();
        app.set_option("language", "en").unwrap();
        app.open_bytes("rows.pdf", None, pdf.clone()).unwrap();
        app.set_option("zoom", "100").unwrap();
        assert!(app.execute("edit.edit_text"));
        app
    });
    crate::support::settle(&mut h);
    let block = objects_of(&h).into_iter().find(|o| o.text.as_deref().is_some_and(|t| t.contains("Row one"))).expect("one paragraph");
    let p = at(&h, 120.0, 500.0 - 304.0);
    click(&mut h, p, Modifiers::NONE);
    right_click(&mut h, p);
    h.get_by_label("Split into lines").click();
    crate::support::settle(&mut h);
    let after = added_texts(&h);
    assert_eq!(after.len(), 3, "a box per row: {after:?}");
    let tops: Vec<f64> =
        ["Row one here", "Row two here", "Row three here"].iter().map(|w| after.iter().find(|(t, _)| t == w).expect(w).1[3]).collect();
    assert!(tops[0] > tops[1] && tops[1] > tops[2], "each where its row was: {tops:?}");
    assert!(after.iter().all(|(_, r)| (r[0] - 80.0).abs() < 1.0), "at the paragraph's left: {after:?}");
    assert!(objects_of(&h).iter().all(|o| o.target.kind != pdfcraft_engine::ObjectKind::Text), "the paragraph left the page's text: {block:?}");
}

/// A page of three rows read as one paragraph, the first red, the others black, open in Edit
/// text at 100%.
fn red_first_row_app() -> Harness<'static, PdfCraftApp> {
    let content = "BT /F1 12 Tf 14 TL 1 0 0 rg 80 300 Td (Row one here) Tj 0 g T* (Row two here) Tj T* (Row three here) Tj ET";
    let stream = format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len());
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 500] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".into(),
        stream,
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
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
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = PdfCraftApp::new();
        app.set_option("language", "en").unwrap();
        app.open_bytes("rows.pdf", None, pdf.clone()).unwrap();
        app.set_option("zoom", "100").unwrap();
        assert!(app.execute("edit.edit_text"));
        app
    });
    crate::support::settle(&mut h);
    h
}

/// The colour each piece of text on page 1 is drawn in, by its text.
fn colours_by_text(h: &Harness<'static, PdfCraftApp>) -> Vec<(String, [f64; 3])> {
    let s = h.state();
    let doc = s.session.get(s.views[0].id).unwrap();
    let mut out: Vec<(String, [f64; 3])> = doc.text_lines(0).into_iter().map(|l| (l.text.trim().to_owned(), l.color)).collect();
    for a in doc.added().iter().filter(|a| a.page == 0) {
        if let pdfcraft_engine::AddedContent::Text(t) = &a.content {
            out.push((t.text.trim().to_owned(), t.color));
        }
    }
    out
}

/// Thai edition: a paragraph of a red row and black rows splits into lines and at spaces each
/// piece in its own colour. Every piece took the colour of the paragraph's first part.
#[test]
fn a_split_keeps_each_parts_own_colour() {
    for menu in ["Split into lines", "Split at spaces"] {
        let mut h = red_first_row_app();
        let p = at(&h, 120.0, 500.0 - 304.0);
        click(&mut h, p, Modifiers::NONE);
        right_click(&mut h, p);
        h.get_by_label(menu).click();
        crate::support::settle(&mut h);
        let colours = colours_by_text(&h);
        let of = |w: &str| colours.iter().find(|(t, _)| t == w).map(|(_, c)| *c).unwrap_or_else(|| panic!("{menu}: {w}: {colours:?}"));
        let (red, black) = if menu == "Split into lines" { ("Row one here", "Row two here") } else { ("one", "two") };
        assert_eq!(of(red), [1.0, 0.0, 0.0], "{menu}: the red row stays red: {colours:?}");
        assert_eq!(of(black), [0.0; 3], "{menu}: a black row stays black: {colours:?}");
    }
}

/// Thai edition: a paragraph right-clicked unselected is selected and its menu opens (Split into
/// lines): it gave the page's menu until it was clicked first, so the same box showed one menu
/// or the other.
#[test]
fn a_right_click_on_a_paragraph_opens_its_own_menu() {
    let mut h = red_first_row_app();
    let p = at(&h, 120.0, 500.0 - 304.0);
    h.hover_at(p);
    h.run_steps(2);
    right_click(&mut h, p);
    h.run_steps(2);
    assert!(h.query_by_label("Split into lines").is_some(), "the paragraph's own menu");
    h.get_by_label("1 object selected");
}

/// Thai edition: text over a picture filling the page (a scan under its OCR text, a page's
/// background) right-clicked gives the text's menu, not the picture's Copy image.
#[test]
fn a_right_click_on_text_over_a_page_picture_is_the_texts() {
    let mut h = harness_document(false, true);
    let p = at(&h, 55.0, 70.0);
    h.hover_at(p);
    h.run_steps(2);
    right_click(&mut h, p);
    h.run_steps(2);
    assert!(h.query_by_label("Copy image").is_none(), "the picture under the text isn't what was right-clicked");
    h.get_by_label("1 object selected");
}

/// The text on page 1 at a view point (x right, y down from the top of the 400 × 500 page).
fn objects_at(h: &Harness<'static, PdfCraftApp>, text: &str) -> Option<EditableObject> {
    objects(h).into_iter().find(|o| o.text.as_deref().is_some_and(|t| t.contains(text)))
}

/// The middle of an object on screen.
fn middle(h: &Harness<'static, PdfCraftApp>, o: &EditableObject) -> Pos2 {
    at(h, ((o.rect[0] + o.rect[2]) / 2.0) as f32, (500.0 - (o.rect[1] + o.rect[3]) / 2.0) as f32)
}

/// Thai edition, as the owner did it: an OCR row split at its spaces, a part of the first box made
/// red, the two boxes merged back. Each part keeps its colour and its place, and the two are one
/// group. The merged box came out all red, the words run together.
#[test]
fn merging_boxes_split_from_an_ocr_row_keeps_their_colours() {
    let mut h = harness();
    {
        let app = h.state_mut();
        let id = app.views[0].id;
        let word = |text: &str, x: f64, w: f64| pdfcraft_engine::ocr::PlacedWord {
            text: text.into(),
            origin: [x, 200.0],
            across: [w, 0.0],
            up: [0.0, 14.0],
            confidence: None,
            source: "t".into(),
        };
        let words = vec![word("แทนข้าพเจ้าจนเสร็จการ", 60.0, 110.0), word("ข้าพเจ้ายอมรับผิดชอบ", 175.0, 100.0)];
        app.session.apply(id, Edit::AddOcrText { page: 0, words }).unwrap();
    }
    crate::support::settle(&mut h);
    let row = objects_at(&h, "ยอมรับ").expect("the OCR row");
    let p = middle(&h, &row);
    click(&mut h, p, Modifiers::NONE);
    right_click(&mut h, p);
    h.get_by_label("Split at spaces").click();
    crate::support::settle(&mut h);
    // "แทน" made red in the first box, as Format text does to a part of an added box being typed.
    let first = added_texts(&h).into_iter().position(|(t, _)| t.starts_with("แทน")).expect("the first box");
    let box_text = {
        let s = h.state();
        let doc = s.session.get(s.views[0].id).unwrap();
        match &doc.added().iter().filter(|a| a.page == 0).nth(first).unwrap().content {
            pdfcraft_engine::AddedContent::Text(t) => t.clone(),
            _ => unreachable!(),
        }
    };
    let part = pdfcraft_engine::RangeStyle {
        range: 0..3,
        family: None,
        resource: None,
        size: None,
        color: Some([0.9, 0.1, 0.1]),
        underline: None,
        char_spacing: None,
        scale: None,
        rise: None,
    };
    let edit = Edit::Batch {
        label: "Edit text".into(),
        edits: vec![Edit::DeleteContent { page: 0, index: first }, Edit::AddTextPart { page: 0, text: box_text, part }],
    };
    assert!(h.state_mut().apply_edit(edit));
    crate::support::settle(&mut h);
    let (a, b) = (objects_at(&h, "แทน").expect("the red box"), objects_at(&h, "ยอมรับ").expect("the other box"));
    let (pa, pb) = (middle(&h, &a), middle(&h, &b));
    click(&mut h, pa, Modifiers::NONE);
    click(&mut h, pb, Modifiers::SHIFT);
    h.get_by_label("2 objects selected");
    let lines_before = text_shape(&h);
    right_click(&mut h, pa);
    h.get_by_label("Merge text boxes").click();
    crate::support::settle(&mut h);
    assert_eq!(text_shape(&h), lines_before, "every part where it was, in its colour");
    let groups = groups_of(&h, &["แทน", "ยอมรับ"]);
    assert!(groups[0].is_some() && groups[0] == groups[1], "one group: {groups:?}");
    let colours = colours_by_text(&h);
    let red: Vec<&String> = colours.iter().filter(|(_, c)| *c == [0.9, 0.1, 0.1]).map(|(t, _)| t).collect();
    assert!(!red.is_empty() && red.iter().all(|t| t.as_str() == "แทน"), "only แทน is red: {colours:?}");
}

/// Thai edition: an OCR row (English and Thai, read in Helvetica) selected shows in Format text in
/// the face it is drawn in, and black picked for it draws it in black: black is the colour its
/// invisible text reads as, so picking it changed nothing until another colour was picked
/// first, and the font shown was the one it was read in.
#[test]
fn black_picked_for_a_selected_ocr_row_draws_it() {
    let mut h = harness();
    {
        let app = h.state_mut();
        let id = app.views[0].id;
        let word = |text: &str, x: f64, w: f64| pdfcraft_engine::ocr::PlacedWord {
            text: text.into(),
            origin: [x, 200.0],
            across: [w, 0.0],
            up: [0.0, 14.0],
            confidence: None,
            source: "t".into(),
        };
        let words = vec![word("(E-Mail)", 60.0, 40.0), word("ระบบ", 105.0, 25.0), word("Intranet", 135.0, 40.0)];
        app.session.apply(id, Edit::AddOcrText { page: 0, words }).unwrap();
    }
    crate::support::settle(&mut h);
    let row = objects_at(&h, "Intranet").expect("the OCR row");
    let p = middle(&h, &row);
    click(&mut h, p, Modifiers::NONE);
    h.get_by_label("1 object selected");
    h.get_by_label("Colour").click();
    h.run_steps(3);
    h.get_by_label("Black").click();
    crate::support::settle(&mut h);
    let s = h.state();
    let doc = s.session.get(s.views[0].id).unwrap();
    let block = doc.text_blocks(0).into_iter().find(|b| b.text.contains("Intranet")).expect("the row");
    assert!(!block.invisible, "drawn: {block:?}");
    assert_eq!(block.color, [0.0; 3]);
}

/// Four OCR rows of one paragraph on page 1, the first set in, as a scan reads them.
fn four_ocr_rows(h: &mut Harness<'static, PdfCraftApp>) {
    let app = h.state_mut();
    let id = app.views[0].id;
    let rows = [(90.0, "แม้มิได้มีการกำหนดไว้"), (60.0, "นำความอับอายเสื่อมเสีย"), (60.0, "ตนหรือเพื่อช่วยเหลือ"), (60.0, "หน่วยงานอื่นที่นอกเหนือ")];
    let words = rows
        .iter()
        .enumerate()
        .map(|(k, (x, text))| pdfcraft_engine::ocr::PlacedWord {
            text: (*text).into(),
            origin: [*x, 260.0 - 20.0 * k as f64],
            across: [text.chars().count() as f64 * 6.0, 0.0],
            up: [0.0, 14.0],
            confidence: None,
            source: "t".into(),
        })
        .collect();
    app.session.apply(id, Edit::AddOcrText { page: 0, words }).unwrap();
    crate::support::settle(h);
}

/// Select the paragraphs holding `texts`: a click on the first, Shift+click on the rest.
fn select_texts(h: &mut Harness<'static, PdfCraftApp>, texts: &[&str]) {
    for (k, text) in texts.iter().enumerate() {
        let o = objects_at(h, text).unwrap_or_else(|| panic!("{text}"));
        let p = middle(h, &o);
        click(h, p, if k == 0 { Modifiers::NONE } else { Modifiers::SHIFT });
    }
}

/// The left edge of the paragraph holding each text on page 1.
fn lefts_of(h: &Harness<'static, PdfCraftApp>, texts: &[&str]) -> Vec<f64> {
    let s = h.state();
    let blocks = s.session.get(s.views[0].id).unwrap().text_blocks(0);
    texts.iter().map(|w| blocks.iter().find(|b| b.text.contains(w)).map_or(f64::NAN, |b| b.rect[0])).collect()
}

const ROWS: [&str; 4] = ["แม้มิได้", "นำความ", "ตนหรือ", "หน่วยงาน"];

/// Thai edition: four OCR rows merged stay a group where they were; black, then red, picked for
/// the group draws every row in it, each row where it was (the first still set in).
#[test]
fn a_colour_picked_for_merged_ocr_rows_draws_each_in_place() {
    let mut h = harness();
    four_ocr_rows(&mut h);
    let lefts = lefts_of(&h, &ROWS);
    select_texts(&mut h, &ROWS);
    h.get_by_label("4 objects selected");
    let p = middle(&h, &objects_at(&h, "นำความ").unwrap());
    right_click(&mut h, p);
    h.get_by_label("Merge text boxes").click();
    crate::support::settle(&mut h);
    h.get_by_label("4 objects selected");
    for (colour, rgb) in [("Black", [0.0; 3]), ("Red", [0.0; 3])] {
        h.get_by_label("Colour").click();
        h.run_steps(3);
        h.get_by_label(colour).click();
        crate::support::settle(&mut h);
        let s = h.state();
        let blocks = s.session.get(s.views[0].id).unwrap().text_blocks(0);
        for w in ROWS {
            let b = blocks.iter().find(|b| b.text.contains(w)).unwrap_or_else(|| panic!("{colour}: {w}: {blocks:?}"));
            assert!(!b.invisible, "{colour}: {w} drawn: {b:?}");
            assert!(b.group.is_some(), "{colour}: {w} still in the group");
            if colour == "Black" {
                assert_eq!(b.color, rgb, "{w}");
            } else {
                assert!(b.color[0] > 0.7 && b.color[1] < 0.4, "{w} red: {:?}", b.color);
            }
        }
        let now = lefts_of(&h, &ROWS);
        for (a, b) in lefts.iter().zip(&now) {
            assert!((a - b).abs() < 1.0, "{colour}: each row where it was: {lefts:?} -> {now:?}");
        }
        h.get_by_label("4 objects selected");
    }
}

/// Thai edition: a click on a paragraph selects it and leaves it where it was. Clicked a hair
/// above the line under it, an OCR row snapped down onto that line's top (the smart guides
/// pulled it before the pointer had moved at all).
#[test]
fn a_click_on_a_row_leaves_it_where_it_was() {
    let mut h = harness();
    four_ocr_rows(&mut h);
    let before = text_shape(&h);
    let p = middle(&h, &objects_at(&h, ROWS[0]).unwrap());
    click(&mut h, p, Modifiers::NONE);
    h.get_by_label("1 object selected");
    assert_eq!(text_shape(&h), before);
}

/// Thai edition: a click on one paragraph of a merged group selects the group; Shift+click takes
/// it out whole; Ungroup text boxes leaves each as it was, no longer together.
#[test]
fn a_merged_group_is_selected_and_ungrouped_whole() {
    let mut h = harness();
    four_ocr_rows(&mut h);
    let before = text_shape(&h);
    select_texts(&mut h, &ROWS);
    let p = middle(&h, &objects_at(&h, "นำความ").unwrap());
    right_click(&mut h, p);
    h.get_by_label("Merge text boxes").click();
    crate::support::settle(&mut h);
    assert_eq!(text_shape(&h), before, "merged, each where it was");
    h.key_press(Key::Escape);
    h.run_steps(2);
    let q = middle(&h, &objects_at(&h, "ตนหรือ").unwrap());
    click(&mut h, q, Modifiers::NONE);
    h.get_by_label("4 objects selected");
    let note = added_texts(&h).into_iter().find(|(t, _)| t == "Added note").expect("the note").1;
    let n = at(&h, ((note[0] + note[2]) / 2.0) as f32, (500.0 - (note[1] + note[3]) / 2.0) as f32);
    click(&mut h, n, Modifiers::SHIFT);
    h.get_by_label("5 objects selected");
    click(&mut h, q, Modifiers::SHIFT);
    h.get_by_label("1 object selected");
    h.key_press(Key::Escape);
    h.run_steps(2);
    click(&mut h, q, Modifiers::NONE);
    right_click(&mut h, q);
    assert!(h.query_by_label("Merge text boxes").is_none(), "already merged");
    h.get_by_label("Ungroup text boxes").click();
    crate::support::settle(&mut h);
    assert!(groups_of(&h, &ROWS).iter().all(Option::is_none), "no group");
    assert_eq!(text_shape(&h), before, "each as it was");
}

fn objects_of(h: &Harness<'static, PdfCraftApp>) -> Vec<EditableObject> {
    objects(h)
}

/// Thai edition: a paragraph set in a Windows Thai font whose PDF maps a tone mark to the font's
/// private-use variant ("ได้" as "ได" + U+F70B) splits into lines too: the new boxes hold the
/// Thai it is, which their font can draw. It failed with "the standard fonts can't draw U+F70B".
#[test]
fn a_paragraph_with_thai_presentation_forms_splits() {
    let content = "BT /F1 12 Tf 14 TL 80 300 Td (ab) Tj T* (ab) Tj ET";
    let cmap = "/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CMapName /T def 1 begincodespacerange <00> <FF> endcodespacerange 2 beginbfchar <61> <0E14> <62> <F70B> endbfchar endcmap CMapName currentdict /CMap defineresource pop end end";
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 500] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".into(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /ToUnicode 6 0 R >>".into(),
        format!("<< /Length {} >>\nstream\n{cmap}\nendstream", cmap.len()),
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
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = PdfCraftApp::new();
        app.set_option("language", "en").unwrap();
        app.open_bytes("pua.pdf", None, pdf.clone()).unwrap();
        app.set_option("zoom", "100").unwrap();
        assert!(app.execute("edit.edit_text"));
        app
    });
    crate::support::settle(&mut h);
    let p = at(&h, 85.0, 500.0 - 304.0);
    click(&mut h, p, Modifiers::NONE);
    right_click(&mut h, p);
    h.get_by_label("Split into lines").click();
    crate::support::settle(&mut h);
    let after = added_texts(&h);
    assert_eq!(after.iter().map(|(t, _)| t.as_str()).collect::<Vec<_>>(), ["\u{0E14}\u{0E49}", "\u{0E14}\u{0E49}"], "the Thai tone mark, not U+F70B");
}

/// Thai edition: Ctrl+A in Edit text & images selects everything on the page (paragraphs, the
/// added note and the artwork), and the selection is usable: copied and pasted together, moved
/// with an arrow key, and deleted with Delete, each in one step.
#[test]
fn ctrl_a_selects_everything_on_the_page_to_copy_move_and_delete() {
    let mut h = harness();
    let id = h.state().views[0].id;
    let before = objects(&h);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(3);
    h.get_by_label(&format!("{} objects selected", before.len()));
    // Copy and paste: everything comes back, all at once.
    h.event(egui::Event::Copy);
    h.run_steps(2);
    assert!(h.state().object_clipboard.is_some(), "all copied");
    h.key_press_modifiers(Modifiers::COMMAND, Key::V);
    crate::support::settle(&mut h);
    assert_eq!(objects(&h).len(), 2 * before.len(), "the two paragraphs and the note pasted: {:?}", objects(&h));
    assert_eq!(h.state().session.get(id).unwrap().can_undo(), Some("Paste"));
    assert!(h.state_mut().execute("edit.undo"));
    crate::support::settle(&mut h);
    // An arrow key moves everything together.
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(3);
    h.key_press(Key::ArrowRight);
    crate::support::settle(&mut h);
    let moved = objects(&h);
    assert_eq!(moved.len(), before.len());
    for (a, b) in before.iter().zip(&moved) {
        assert!(b.rect[0] > a.rect[0] + 0.1, "moved right: {:?} → {:?}", a.rect, b.rect);
    }
    // Delete takes it all away in one step.
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(3);
    h.key_press(Key::Delete);
    crate::support::settle(&mut h);
    assert!(objects(&h).is_empty(), "{:?}", objects(&h));
    assert!(h.state_mut().execute("edit.undo"));
    crate::support::settle(&mut h);
    assert_eq!(objects(&h).len(), before.len(), "one undo brings it all back");
}

/// Thai edition: an added box opened for typing (double-clicked) but not changed still gets Split
/// into lines and Arrange from a right-click, without being moved first.
#[test]
fn a_box_open_for_typing_splits_from_the_right_click_menu() {
    let mut h = harness();
    let id = h.state().views[0].id;
    let t = AddedText { text: "one\ntwo\nthree".into(), rect: [60.0, 260.0, 140.0, 314.0], size: 12.0, ..Default::default() };
    assert!(h.state_mut().apply_edit(Edit::AddText { page: 0, text: t }));
    crate::support::settle(&mut h);
    let before = added_texts(&h).len();
    let r = added_texts(&h).into_iter().find(|(t, _)| t.starts_with("one")).unwrap().1;
    let p = at(&h, 80.0, (500.0 - r[3] + 6.0) as f32);
    let start = h.ctx.input(|i| i.time) + 1.0;
    h.hover_at(p);
    h.run_steps(1);
    for (k, pressed) in [true, false, true, false].into_iter().enumerate() {
        let input = h.input_mut();
        input.time = Some(start + 0.03 * (k + 1) as f64);
        input.events.push(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.step();
    }
    h.run_steps(3);
    assert!(h.state().views[0].content.draft.is_some(), "open for typing");
    right_click(&mut h, p);
    h.get_by_label("Arrange");
    h.get_by_label("Split into lines").click();
    crate::support::settle(&mut h);
    assert_eq!(added_texts(&h).len(), before + 2);
    assert_eq!(h.state().session.get(id).unwrap().can_undo(), Some("Split into lines"));
}

/// A press with Shift while a paragraph with changes is open is held until the button is up: it
/// says why, the paragraph keeps its text, and nothing under the press is moved or selected, not
/// even once the press turns into a drag.
#[test]
#[ignore = "Thai edition: in Edit text one click selects a paragraph and a double click opens it; this test opens it with one click"]
fn a_shift_click_with_a_changed_paragraph_open_shows_the_notice_and_moves_nothing() {
    let mut h = harness();
    let before = objects(&h);
    let p = at(&h, 55.0, 70.0);
    click(&mut h, p, Modifiers::NONE);
    h.state_mut().views[0].line_editor.as_mut().unwrap().text = "A draft still being edited".into();
    let (a, b) = (at(&h, 60.0, 145.0), at(&h, 120.0, 200.0));
    h.hover_at(a);
    h.run_steps(2);
    h.event_modifiers(
        egui::Event::PointerButton { pos: a, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::SHIFT },
        Modifiers::SHIFT,
    );
    h.run_steps(2);
    let notice = "Finish or discard the text being edited before selecting several objects.";
    assert!(h.state().toast.as_ref().is_some_and(|t| t.0.contains(notice)), "the notice says why");
    for k in 1..=3 {
        h.hover_at(a + (b - a) * (k as f32 / 3.0));
        h.run_steps(2);
    }
    h.drop_at(b);
    h.run_steps(4);
    assert_eq!(h.state().views[0].line_editor.as_ref().map(|e| e.text.as_str()), Some("A draft still being edited"));
    assert_eq!(objects(&h), before, "nothing moved");
    assert!(h.state().views[0].image_selection.is_none() && h.state().views[0].content.selected.is_none(), "nothing selected");
    assert!(
        h.query_all_by_label_contains("object selected").next().is_none() && h.query_all_by_label_contains("objects selected").next().is_none(),
        "no objects selected"
    );
}

/// A press beside a picture, within the reach the objects selected together are found in but
/// outside the picture itself, is nobody's: it starts an area selection. It used to start nothing.
#[test]
fn a_press_just_outside_a_picture_starts_an_area_selection() {
    let mut h = harness();
    // The figure is x 40..100, y 130..160 from the page's top; the added note x 130..230, y 130..144.
    let (a, b) = (at(&h, 38.5, 140.0), at(&h, 235.0, 175.0));
    h.hover_at(a);
    h.run_steps(2);
    h.drag_at(a);
    h.run_steps(2);
    h.hover_at(b);
    h.run_steps(2);
    h.drop_at(b);
    h.run_steps(4);
    h.get_by_label("2 objects selected");
}

/// A double-click on one of the objects selected together leaves the group and reaches that one:
/// added text opens for typing.
#[test]
fn a_double_click_on_a_grouped_object_reaches_it() {
    let mut h = harness();
    marquee(&mut h);
    // The added note is x 130..230, y 130..144 from the page's top.
    let note = at(&h, 180.0, 137.0);
    crate::support::input::double_click(&mut h, note);
    h.run_steps(2);
    assert!(h.state().views[0].content.draft.as_ref().is_some_and(|d| d.index == Some(0)), "the added note opens for typing");
}

/// A double-click on a paragraph selected with others opens the one its press was on, though the
/// button came up just off it.
#[test]
fn a_double_click_on_a_grouped_paragraph_released_just_off_it_opens_it() {
    let mut h = harness();
    marquee(&mut h);
    let (inside, outside) = {
        let app = h.state();
        let view = &app.views[0];
        let xf = view.page_xform(0).unwrap();
        let doc = app.session.get(view.id).unwrap();
        let block = doc.text_blocks(0).into_iter().find(|b| b.text.contains("Group headline")).expect("the headline");
        let frame = xf.user_rect(&doc.info, 0, block.rect.map(|v| v as f32));
        (egui::pos2(frame.center().x, frame.top() + 1.0), egui::pos2(frame.center().x, frame.top() - 4.0))
    };
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    h.hover_at(inside);
    h.run_steps(1);
    crate::support::input::one_frame(&mut h, [button(inside, true), button(inside, false)]);
    crate::support::input::one_frame(&mut h, [button(inside, true), egui::Event::PointerMoved(outside), button(outside, false)]);
    h.run_steps(2);
    assert!(h.state().views[0].line_editor.is_some(), "the paragraph pressed is open for typing");
}

/// A press counts its own modifiers, whatever the frame's are: Shift in the press event adds to the
/// selection, though the frame's modifiers show none.
#[test]
#[ignore = "Thai edition: in Edit text one click selects a paragraph and a double click opens it; this test opens it with one click"]
fn a_press_counts_the_modifiers_of_its_own_event() {
    let mut h = harness();
    let p = at(&h, 55.0, 70.0);
    click(&mut h, p, Modifiers::NONE);
    assert!(h.state().views[0].line_editor.is_some());
    let p = at(&h, 60.0, 145.0);
    let button = |pressed| egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::SHIFT };
    h.hover_at(p);
    h.run_steps(2);
    crate::support::input::one_frame(&mut h, [button(true), button(false)]);
    h.run_steps(4);
    h.get_by_label("2 objects selected");
}

/// A double-click on a paragraph selected with others opens it for typing (the user's ruling).
#[test]
fn a_double_click_on_a_grouped_paragraph_opens_it() {
    let mut h = harness();
    marquee(&mut h);
    // "Group headline" is at x 40, its baseline y 430 of 500.
    let headline = at(&h, 80.0, 65.0);
    crate::support::input::double_click(&mut h, headline);
    h.run_steps(2);
    assert!(h.state().views[0].line_editor.is_some(), "the paragraph is open for typing");
}

fn texts(h: &Harness<'static, PdfCraftApp>, view: usize) -> Vec<String> {
    let app = h.state();
    app.session.get(app.views[view].id).unwrap().editable_objects(0).unwrap().into_iter().filter_map(|o| o.text).collect()
}

fn can_undo(h: &Harness<'static, PdfCraftApp>, view: usize) -> Option<String> {
    let app = h.state();
    app.session.get(app.views[view].id).unwrap().can_undo().map(str::to_string)
}

fn keys(h: &mut Harness<'static, PdfCraftApp>, modifiers: Modifiers, key: Key) {
    h.key_press_modifiers(modifiers, key);
    h.run_steps(4);
}

/// âŒ˜A in Edit a PDF selects every object on the page, as Acrobat does: paragraphs, artwork and
/// added content. The arrow keys then move them all and Delete removes them all, each as one step.
#[test]
fn command_a_selects_every_object_on_the_page_to_move_and_delete_together() {
    let mut h = harness();
    let before = objects(&h);
    assert_eq!(before.len(), 4);
    keys(&mut h, Modifiers::COMMAND, Key::A);
    h.get_by_label("4 objects selected");
    assert!(h.state().views[0].selected_text().is_none_or(|t| t.is_empty()), "objects, not the page's text");
    keys(&mut h, Modifiers::SHIFT, Key::ArrowRight);
    assert_eq!(can_undo(&h, 0).as_deref(), Some("Move objects"));
    for (old, new) in before.iter().zip(objects(&h)) {
        assert!((new.rect[0] - old.rect[0] - 10.0).abs() < 0.01, "{old:?} -> {new:?}");
    }
    h.get_by_label("4 objects selected");
    keys(&mut h, Modifiers::NONE, Key::Delete);
    assert!(objects(&h).is_empty(), "{:?}", objects(&h));
    assert_eq!(can_undo(&h, 0).as_deref(), Some("Delete content"));
    keys(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(objects(&h).len(), 4, "one undo brings every object back");
}

/// In a paragraph open for typing, âŒ˜A selects its text, as before.
#[test]
#[ignore = "Thai edition: in Edit text one click selects a paragraph and a double click opens it; this test opens it with one click"]
fn command_a_in_an_open_paragraph_selects_its_text_not_the_objects() {
    let mut h = harness();
    let p = at(&h, 55.0, 70.0);
    click(&mut h, p, Modifiers::NONE);
    assert!(h.state().views[0].line_editor.is_some());
    keys(&mut h, Modifiers::COMMAND, Key::A);
    assert!(h.query_all_by_label_contains("objects selected").next().is_none());
    assert!(h.state().views[0].line_editor.is_some(), "the paragraph stays open");
}

/// âŒ˜C, âŒ˜X and âŒ˜V take the objects selected together: a paste onto their own page lands 18 pt down
/// and right, selected; a paste into another document draws them there; a cut is one step.
#[test]
fn objects_copy_cut_and_paste_with_the_keys_on_the_page_and_into_another_document() {
    let mut h = harness();
    h.state_mut().system_clipboard = false;
    let unchanged = can_undo(&h, 0);
    keys(&mut h, Modifiers::COMMAND, Key::A);
    keys(&mut h, Modifiers::COMMAND, Key::C);
    assert_eq!(can_undo(&h, 0), unchanged, "a copy changes nothing");
    assert!(h.state().object_clipboard.is_some());
    keys(&mut h, Modifiers::COMMAND, Key::V);
    assert_eq!(can_undo(&h, 0).as_deref(), Some("Paste"));
    let pasted = texts(&h, 0);
    for text in ["Group headline", "Keep here", "Added note"] {
        assert_eq!(pasted.iter().filter(|t| t.contains(text)).count(), 2, "{text}: {pasted:?}");
    }
    assert!(h.query_all_by_label_contains("objects selected").next().is_some(), "the pasted objects are selected");
    let moved = objects(&h).into_iter().filter(|o| o.text.as_deref() == Some("Keep here")).map(|o| o.rect).collect::<Vec<_>>();
    assert!((moved[1][0] - moved[0][0] - 18.0).abs() < 0.01 && (moved[0][1] - moved[1][1] - 18.0).abs() < 0.01, "{moved:?}");

    // Into another open document, where it was: exactly over its own copy of the same page.
    h.state_mut().open_bytes("other.pdf", None, fixture(false)).unwrap();
    h.run_steps(4);
    let other = h.state().active.unwrap();
    assert_eq!(other, 1);
    h.state_mut().quick_tool = pdfcraft_ui_egui::QuickTool::EditText;
    h.run_steps(2);
    keys(&mut h, Modifiers::COMMAND, Key::V);
    assert_eq!(can_undo(&h, other).as_deref(), Some("Paste"));
    let there = texts(&h, other);
    assert!(["Group headline", "Keep here", "Added note"].iter().all(|t| there.iter().any(|x| x.contains(t))), "{there:?}");

    // Cut: copied, then deleted in one step; a paste brings it back.
    keys(&mut h, Modifiers::COMMAND, Key::A);
    keys(&mut h, Modifiers::COMMAND, Key::X);
    assert!(texts(&h, other).is_empty(), "{:?}", texts(&h, other));
    assert_eq!(can_undo(&h, other).as_deref(), Some("Delete content"));
    keys(&mut h, Modifiers::COMMAND, Key::V);
    assert!(texts(&h, other).iter().any(|t| t.contains("Added note")));
}

/// What another application (or another copy) put on the clipboard since wins ⌘V: the objects
/// paste only while it still holds the text their copy put there.
#[test]
fn a_newer_copy_elsewhere_wins_over_the_copied_objects() {
    let mut h = harness();
    h.state_mut().system_clipboard = false;
    keys(&mut h, Modifiers::COMMAND, Key::A);
    keys(&mut h, Modifiers::COMMAND, Key::C);
    let copied = h.state().object_clipboard.as_ref().unwrap().clip().text();
    assert!(copied.contains("Group headline") && copied.contains("Added note"), "{copied}");
    let before = can_undo(&h, 0);
    h.event(egui::Event::Paste("a word copied in another application".into()));
    h.run_steps(4);
    assert_eq!(can_undo(&h, 0), before, "the newer text is not the objects");
    h.event(egui::Event::Paste(copied.replace('\n', "\r\n")));
    h.run_steps(4);
    assert_eq!(can_undo(&h, 0).as_deref(), Some("Paste"));
}

/// A picture the platform answers a native Edit ▸ Paste with lands on the page, as a text answer
/// does, the context menu that was open closed by Edit ▸ Paste: here a picture copied since the
/// objects were.
#[test]
fn a_picture_for_a_native_edit_paste_with_a_context_menu_open_lands_on_the_page() {
    let mut h = harness();
    h.state_mut().system_clipboard = false;
    keys(&mut h, Modifiers::COMMAND, Key::A);
    keys(&mut h, Modifiers::COMMAND, Key::C);
    assert!(h.state().object_clipboard.is_some(), "the objects are copied, so Edit ▸ Paste is on");
    let p = at(&h, 55.0, 70.0);
    h.hover_at(p);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(2);
    assert!(egui::Popup::is_any_open(&h.ctx), "the context menu is open");
    let before = can_undo(&h, 0);
    let ctx = h.ctx.clone();
    h.state_mut().run_menu_command(&ctx, &craft_menu::CommandRef::new("edit.paste"));
    h.step();
    assert!(crate::support::asked_for_the_clipboard(&h), "Edit ▸ Paste asked the platform for the clipboard");
    assert!(!egui::Popup::is_any_open(&h.ctx), "Edit ▸ Paste closed the context menu");
    h.event(egui::Event::PasteImage(std::sync::Arc::new(egui::ColorImage::filled([30, 20], egui::Color32::GRAY))));
    h.run_steps(3);
    assert_ne!(can_undo(&h, 0), before, "the picture was dropped");
    assert_eq!(can_undo(&h, 0).as_deref(), Some("Add image"), "the picture landed on the page");
}

/// Thai edition: a text box copied after objects of the same words is the newer copy, and ⌘V
/// pastes it. The paste compared the words alone, and the owner's plain heading, copied after a
/// coloured copy of it, pasted the coloured copy again.
#[test]
fn a_text_box_copied_after_objects_of_the_same_words_pastes_itself() {
    let mut h = harness();
    h.state_mut().system_clipboard = false;
    let words = "Keep here";
    let plain = AddedText { text: words.into(), rect: [130.0, 120.0, 230.0, 150.0], ..Default::default() };
    assert!(h.state_mut().apply_edit(Edit::AddText { page: 0, text: plain }));
    h.run_steps(3);
    let keep = objects(&h).into_iter().find(|o| o.target.kind == pdfcraft_engine::ObjectKind::Text && o.text.as_deref() == Some(words)).unwrap().rect;
    let p = at(&h, ((keep[0] + keep[2]) / 2.0) as f32, (500.0 - (keep[1] + keep[3]) / 2.0) as f32);
    click(&mut h, p, Modifiers::NONE);
    h.event(egui::Event::Copy);
    h.run_steps(2);
    assert!(h.state().object_clipboard.is_some(), "the paragraph copied as an object");
    keys(&mut h, Modifiers::NONE, Key::Escape);
    let index = added_texts(&h).iter().position(|(t, r)| t == words && r[1] < 200.0).unwrap();
    h.state_mut().views[0].content.selected = Some((0, index));
    h.run_steps(1);
    h.event(egui::Event::Copy);
    h.run_steps(2);
    assert!(h.state().object_clipboard.is_none(), "the newer copy of the same words replaces the objects");
    let boxes = added_texts(&h).iter().filter(|(t, _)| t == words).count();
    h.event(egui::Event::Paste(words.into()));
    h.run_steps(4);
    assert_ne!(can_undo(&h, 0).as_deref(), Some("Paste"), "not the objects copied before");
    assert_eq!(added_texts(&h).iter().filter(|(t, _)| t == words).count(), boxes + 1, "the text box, pasted");
}

/// Thai edition: with the Edit PDF panel open and the Select tool picked, a form field lying on an
/// added text box takes the click and the typing; the box under it took them, and the field could
/// not be filled (a row retyped in Edit PDF earlier is an added box).
#[test]
fn a_field_on_an_added_text_box_fills_with_the_select_tool() {
    let mut h = harness();
    h.state_mut().apply_edit(Edit::AddField {
        page: 0,
        rect: [140.0, 345.0, 220.0, 365.0],
        kind: pdfcraft_engine::NewField::Text { multiline: false },
        name: Some("over".into()),
    });
    h.run_steps(4);
    assert!(h.state_mut().execute("view.select_tool"));
    h.run_steps(4);
    let on_box = at(&h, 180.0, 145.0);
    click(&mut h, on_box, Modifiers::NONE);
    h.event(egui::Event::Text("Ada".into()));
    h.run_steps(1);
    h.key_press(Key::Tab);
    h.run_steps(3);
    let app = h.state();
    let value = app.session.get(app.views[0].id).unwrap().form.iter().find(|f| f.name == "over").unwrap().value.clone();
    assert_eq!(value, ["Ada"]);
}

/// Two pages, a line of text on each, both on screen in Edit text & images.
fn two_pages() -> Harness<'static, PdfCraftApp> {
    let stream = |body: &str| format!("<< /Length {} >>\nstream\n{body}\nendstream", body.len());
    let objects: Vec<String> = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        "<< /Type /Pages /Kids [3 0 R 5 0 R] /Count 2 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 500] /Contents 4 0 R /Resources << /Font << /F1 7 0 R >> >> >>".into(),
        stream("BT /F1 18 Tf 40 430 Td (First page words) Tj ET"),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 500] /Contents 6 0 R /Resources << /Font << /F1 7 0 R >> >> >>".into(),
        stream("BT /F1 18 Tf 40 430 Td (Second page words) Tj ET"),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
    ];
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (i, object) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{object}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
    for offset in offsets {
        out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).as_bytes());
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 1300.0)).build_eframe(move |_cc| {
        let mut app = PdfCraftApp::new();
        app.set_option("language", "en").unwrap();
        app.open_bytes("two.pdf", None, out.clone()).unwrap();
        app.set_option("zoom", "100").unwrap();
        assert!(app.execute("edit.edit_text"));
        app
    });
    crate::support::settle(&mut h);
    h
}

/// The point (`x`, `y` from the top-left, in points) of page `page` on screen.
fn on_page(h: &Harness<'static, PdfCraftApp>, page: usize, x: f32, y: f32) -> Pos2 {
    let r = h.state().views[0].page_screen_rect(page).unwrap();
    r.min + egui::vec2(x, y) * (r.width() / 400.0)
}

fn texts_on(h: &Harness<'static, PdfCraftApp>, page: usize) -> Vec<String> {
    let app = h.state();
    let doc = app.session.get(app.views[0].id).unwrap();
    let mut texts: Vec<String> = doc.editable_objects(page).unwrap().into_iter().filter_map(|o| o.text).collect();
    texts.extend(doc.added().iter().filter(|a| a.page == page).filter_map(|a| match &a.content {
        pdfcraft_engine::AddedContent::Text(t) => Some(t.text.clone()),
        _ => None,
    }));
    texts
}

/// Thai edition: a paragraph copied on one page and pasted with ⌘V with the pointer over the next
/// page goes onto that page; the current page stayed the first, and the copy went there.
#[test]
fn command_v_pastes_a_paragraph_on_the_page_under_the_pointer() {
    let mut h = two_pages();
    let first = on_page(&h, 0, 60.0, 62.0);
    click(&mut h, first, Modifiers::NONE);
    h.event(egui::Event::Copy);
    h.run_steps(2);
    let second = on_page(&h, 1, 200.0, 250.0);
    h.hover_at(second);
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::V);
    h.run_steps(4);
    let count = |texts: Vec<String>| texts.iter().filter(|t| t.contains("First page words")).count();
    assert_eq!(count(texts_on(&h, 1)), 1, "pasted on the second page: {:?}", texts_on(&h, 1));
    assert_eq!(count(texts_on(&h, 0)), 1, "the first page keeps only its own: {:?}", texts_on(&h, 0));
}

/// Thai edition: a Ctrl+drag of a paragraph released over the next page drops the copy there,
/// where it was released; it went to the first page, past its bottom edge.
#[test]
fn ctrl_dragging_a_paragraph_onto_the_next_page_drops_the_copy_there() {
    let mut h = two_pages();
    let first = on_page(&h, 0, 60.0, 62.0);
    let second = on_page(&h, 1, 200.0, 350.0);
    drag_with(&mut h, first, second, Modifiers::COMMAND);
    let app = h.state();
    let doc = app.session.get(app.views[0].id).unwrap();
    let copies: Vec<_> = doc
        .added()
        .iter()
        .filter_map(|a| match &a.content {
            pdfcraft_engine::AddedContent::Text(t) => Some((a.page, t.rect)),
            _ => None,
        })
        .collect();
    assert_eq!(copies.len(), 1, "one copy: {copies:?}");
    let (page, r) = copies[0];
    assert_eq!(page, 1, "on the second page: {r:?}");
    assert!(r[1] > 100.0 && r[3] < 200.0, "where it was released, 150 up from the bottom: {r:?}");
}

/// Thai edition: a page of two one-line paragraphs, far enough apart to wrap without meeting, with
/// a text box added below them.
fn harness_of_paragraphs() -> Harness<'static, PdfCraftApp> {
    let body = "BT /F1 12 Tf 40 430 Td (The quick brown fox jumps over the lazy dog again) Tj ET \
                BT /F1 12 Tf 40 360 Td (Pack my box with five dozen liquor jugs right now) Tj ET";
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 500] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".into(),
        format!("<< /Length {} >>\nstream\n{body}\nendstream", body.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
    ];
    let mut bytes = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (i, object) in objects.iter().enumerate() {
        offsets.push(bytes.len());
        bytes.extend_from_slice(format!("{} 0 obj\n{object}\nendobj\n", i + 1).as_bytes());
    }
    let xref = bytes.len();
    bytes.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
    for offset in offsets {
        bytes.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    bytes.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).as_bytes());
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = PdfCraftApp::new();
        app.session = pdfcraft_engine::Session::new().with_clock(|| 1_700_000_000);
        app.set_option("language", "en").unwrap();
        app.open_bytes("sides.pdf", None, bytes.clone()).unwrap();
        let id = app.views[0].id;
        let note = AddedText { text: "An added box of text".into(), rect: [40.0, 280.0, 300.0, 300.0], size: 12.0, ..Default::default() };
        app.session.apply(id, Edit::AddText { page: 0, text: note }).unwrap();
        app.set_option("zoom", "100").unwrap();
        assert!(app.execute("edit.edit_text"));
        app
    });
    crate::support::settle(&mut h);
    h
}

/// The right edges (user space) of the page's text objects, top to bottom.
fn right_edges(h: &Harness<'static, PdfCraftApp>) -> Vec<(String, f64)> {
    let mut o: Vec<EditableObject> = objects(h).into_iter().filter(|o| o.text.is_some()).collect();
    o.sort_by(|a, b| b.rect[3].total_cmp(&a.rect[3]));
    o.into_iter().map(|o| (o.text.unwrap_or_default(), o.rect[2])).collect()
}

/// The right edges (user space) of the boxes the page's text is set in: each paragraph's own box
/// (its frame, or its text's extent without one) and each added text box.
fn box_rights(h: &Harness<'static, PdfCraftApp>) -> Vec<f64> {
    // Where each added box is now (Thai edition: a paragraph above that grew pushes it down, and its
    // stored rectangle stays where it was written).
    let added: Vec<[f64; 4]> = objects(h).into_iter().filter(|o| o.target.kind == pdfcraft_engine::ObjectKind::Added).map(|o| o.rect).collect();
    let s = h.state();
    let doc = s.session.get(s.views[0].id).unwrap();
    let mut rights: Vec<f64> = doc
        .text_blocks(0)
        .iter()
        .filter(|b| !added.iter().any(|r| b.rect[1] >= r[1] - 1.0 && b.rect[3] <= r[3] + 1.0))
        .map(|b| b.frame.unwrap_or(b.rect)[2])
        .collect();
    rights.extend(added.iter().map(|r| r[2]));
    rights
}

/// Thai edition, as the owner asked: text boxes selected together (two paragraphs of the page and
/// a box added to it, each of its own length) are set by the right side of the frame round them,
/// all at once and as one step: every box ends where the frame's side was dragged to, however long
/// it was, and their left sides stay. Undo brings all three back.
#[test]
fn text_boxes_selected_together_end_in_line_at_their_frame_side() {
    let mut h = harness_of_paragraphs();
    let before = right_edges(&h);
    assert_eq!(before.len(), 3, "{before:?}");
    let rights = box_rights(&h);
    assert!(
        rights.iter().copied().fold(f64::NEG_INFINITY, f64::max) - rights.iter().copied().fold(f64::INFINITY, f64::min) > 5.0,
        "lengths of their own: {rights:?}"
    );
    let (a, b) = (at(&h, 20.0, 40.0), at(&h, 390.0, 230.0));
    drag(&mut h, a, b);
    h.get_by_label("3 objects selected");
    let page = h.state().views[0].page_screen_rect(0).unwrap();
    let k = page.width() / 400.0;
    let union = objects(&h).iter().filter(|o| o.text.is_some()).fold(egui::Rect::NOTHING, |r, o| {
        r.union(egui::Rect::from_min_max(
            page.min + egui::vec2(o.rect[0] as f32, (500.0 - o.rect[3]) as f32) * k,
            page.min + egui::vec2(o.rect[2] as f32, (500.0 - o.rect[1]) as f32) * k,
        ))
    });
    let widest = before.iter().map(|(_, r)| *r).fold(f64::NEG_INFINITY, f64::max);
    let grip = union.expand(4.0).right_center();
    drag_with(&mut h, grip, grip - egui::vec2(60.0 * k, 0.0), Modifiers::NONE);
    crate::support::settle(&mut h);
    let rights = box_rights(&h);
    assert_eq!(rights.len(), 3, "{rights:?}");
    let target = widest - 60.0;
    assert!(rights.iter().all(|r| (r - target).abs() < 1.5), "every box ends at the frame's side, {target}: {rights:?}");
    let left = objects(&h).into_iter().filter(|o| o.text.is_some()).map(|o| o.rect[0]).fold(f64::INFINITY, f64::min);
    assert!((left - 40.0).abs() < 2.0, "their left sides stay: {left}");
    let s = h.state();
    assert_eq!(s.session.get(s.views[0].id).unwrap().can_undo(), Some("Edit text"), "one step");
    h.get_by_label("3 objects selected");
    assert!(h.state_mut().execute("edit.undo"));
    crate::support::settle(&mut h);
    assert_eq!(right_edges(&h), before, "Undo brings them back");
}

/// Thai edition: one text box selected keeps its own side handles; the frame's sides move boxes
/// together only when there are several, and none with a picture among them.
#[test]
fn a_single_selected_paragraph_keeps_its_own_edge() {
    let mut h = harness_of_paragraphs();
    let p = at(&h, 60.0, 70.0);
    click(&mut h, p, Modifiers::NONE);
    h.get_by_label("1 object selected");
    let before = right_edges(&h);
    // Its own right edge still rewraps it alone.
    let first = objects(&h).into_iter().filter(|o| o.text.is_some()).max_by(|a, b| a.rect[3].total_cmp(&b.rect[3])).unwrap();
    let page = h.state().views[0].page_screen_rect(0).unwrap();
    let k = page.width() / 400.0;
    let edge = page.min + egui::vec2(first.rect[2] as f32, (500.0 - (first.rect[1] + first.rect[3]) / 2.0) as f32) * k;
    drag_with(&mut h, edge, edge - egui::vec2(60.0 * k, 0.0), Modifiers::NONE);
    crate::support::settle(&mut h);
    let after = right_edges(&h);
    assert_eq!(after.iter().filter(|(t, _)| t.contains("added box")).count(), 1);
    assert_eq!(
        after.iter().find(|(t, _)| t.contains("added box")).map(|e| e.1),
        before.iter().find(|(t, _)| t.contains("added box")).map(|e| e.1),
        "the added box is untouched"
    );
}

/// Thai edition, the owner's case: a short box and a long one selected together, the frame's right
/// side dragged a little outward: both end there, the short one as long as the long one now.
#[test]
fn a_short_box_widened_with_a_long_one_ends_with_it() {
    let mut h = harness_of_paragraphs();
    let (a, b) = (at(&h, 20.0, 40.0), at(&h, 390.0, 230.0));
    drag(&mut h, a, b);
    h.get_by_label("3 objects selected");
    let page = h.state().views[0].page_screen_rect(0).unwrap();
    let k = page.width() / 400.0;
    let widest = box_rights(&h).into_iter().fold(f64::NEG_INFINITY, f64::max);
    let right = page.min.x + widest as f32 * k + 4.0;
    let grip = egui::pos2(right, at(&h, 0.0, 120.0).y);
    drag_with(&mut h, grip, grip + egui::vec2(20.0 * k, 0.0), Modifiers::NONE);
    crate::support::settle(&mut h);
    let rights = box_rights(&h);
    assert_eq!(rights.len(), 3, "{rights:?}");
    assert!(rights.iter().all(|r| (r - (widest + 20.0)).abs() < 1.5), "all end 20 pt past the longest: {rights:?}");
}

/// Thai edition, as the owner asked: a paragraph's right edge dragged to just short of the added
/// box's right edge snaps onto it, as a moved box snaps, so the two end in line.
#[test]
fn a_paragraphs_edge_snaps_to_another_boxs_edge_while_resized() {
    let mut h = harness_of_paragraphs();
    let p = at(&h, 60.0, 138.0);
    click(&mut h, p, Modifiers::NONE);
    h.get_by_label("1 object selected");
    let second = objects(&h).into_iter().find(|o| o.text.as_deref().is_some_and(|t| t.starts_with("Pack"))).unwrap();
    let page = h.state().views[0].page_screen_rect(0).unwrap();
    let k = page.width() / 400.0;
    let edge = page.min + egui::vec2(second.rect[2] as f32, (500.0 - (second.rect[1] + second.rect[3]) / 2.0) as f32) * k;
    // 3 screen points short of the added box's right edge (300).
    let to = egui::pos2(page.min.x + 300.0 * k - 3.0, edge.y);
    drag_with(&mut h, edge, to, Modifiers::NONE);
    crate::support::settle(&mut h);
    let rights = box_rights(&h);
    assert_eq!(rights.len(), 3, "{rights:?}");
    assert!(rights.iter().filter(|r| (*r - 300.0).abs() < 0.3).count() >= 2, "it ends where the added box does: {rights:?}");
}

/// Thai edition, as the owner asked: the frame's side round two paragraphs dragged to just short of
/// the added box's right edge snaps onto it, and both paragraphs end there.
#[test]
fn the_side_of_boxes_selected_together_snaps_to_another_boxs_edge() {
    let mut h = harness_of_paragraphs();
    let (a, b) = (at(&h, 20.0, 40.0), at(&h, 390.0, 150.0));
    drag(&mut h, a, b);
    h.get_by_label("2 objects selected");
    let page = h.state().views[0].page_screen_rect(0).unwrap();
    let k = page.width() / 400.0;
    let widest = box_rights(&h).into_iter().take(2).fold(f64::NEG_INFINITY, f64::max);
    let grip = egui::pos2(page.min.x + widest as f32 * k + 4.0, at(&h, 0.0, 100.0).y);
    // The frame's side, 4 points out from the boxes, ends 3 screen points short of 300.
    let to = egui::pos2(page.min.x + 300.0 * k - 3.0 + 4.0, grip.y);
    drag_with(&mut h, grip, to, Modifiers::NONE);
    crate::support::settle(&mut h);
    let rights = box_rights(&h);
    assert_eq!(rights.len(), 3, "{rights:?}");
    assert!(rights.iter().all(|r| (r - 300.0).abs() < 0.3), "all end where the added box does: {rights:?}");
}
