//! Thai edition: Format text on page text the way a person uses it. Edit text & images, a
//! double-click on the paragraph, a part selected with Shift and the arrow keys, then Bold,
//! Italic, Underline, a colour or a size from the panel, and a click outside. Each step must leave
//! every letter as asked and in the font it was in: the owner's "สัญ" made italic turned
//! Jasmine UPC (2026-12-11), as the paragraph's font name read as no family.
//!
//! `PDFCRAFT_FORMAT_SWEEP=<seeds>x<steps>` runs longer (default 2x8); `PDFCRAFT_FORMAT_SEED=N`
//! runs one seed.

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use pdfcraft_engine::{AddedText, Edit, FontFamily, Session};
use pdfcraft_ui_egui::PdfCraftApp;

const TEXT: &str = "หนังสือสัญญา Computer System";

/// One letter: bold, italic, size (tenths), colour (hundredths), underline, family.
type Look = (bool, bool, i64, [i64; 3], bool, Option<FontFamily>);

/// The paragraph's text, its letters with their looks by byte, and its rectangle.
type Paragraph = (String, Vec<(usize, Look)>, [f64; 4]);

/// The choices: random from a seed, or written out (where a step starts, how long, what).
enum Dice {
    Seed(u64),
    Script(std::collections::VecDeque<usize>),
}

impl Dice {
    fn next(&mut self, n: usize) -> usize {
        match self {
            Dice::Seed(s) => {
                *s = s.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                ((*s >> 33) as usize) % n.max(1)
            }
            Dice::Script(steps) => steps.pop_front().unwrap_or(0) % n.max(1),
        }
    }
}

/// A page with `TEXT` as text of the page in `family`, 16 pt, across user space y 690–710.
fn page_in(family: FontFamily) -> Vec<u8> {
    let mut s = Session::new();
    let pdf = s.create_blank(595.0, 842.0, 1).unwrap();
    let id = s.open("blank.pdf", None, pdf, None).unwrap();
    let text = AddedText { text: TEXT.into(), rect: [60.0, 690.0, 540.0, 710.0], family, size: 16.0, ..Default::default() };
    s.apply(id, Edit::AddText { page: 0, text }).unwrap();
    s.apply(id, Edit::ReleaseContent { page: 0, index: 0 }).unwrap();
    s.save_bytes(id).unwrap().to_vec()
}

fn harness(bytes: Vec<u8>) -> Harness<'static, PdfCraftApp> {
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

fn at(h: &Harness<'static, PdfCraftApp>, x: f64, y: f64) -> egui::Pos2 {
    let r = h.state().views[0].page_screen_rect(0).expect("on screen");
    egui::pos2(r.left() + x as f32 / 595.0 * r.width(), r.top() + (842.0 - y as f32) / 842.0 * r.height())
}

fn press(h: &mut Harness<'static, PdfCraftApp>, at: egui::Pos2, times: usize) {
    h.hover_at(at);
    h.run_steps(2);
    let start = h.ctx.input(|i| i.time) + 1.0;
    for k in 0..times * 2 {
        let input = h.input_mut();
        input.time = Some(start + 0.03 * (k + 1) as f64);
        input.events.push(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed: k % 2 == 0,
            modifiers: Modifiers::NONE,
        });
        h.step();
    }
    h.run_steps(4);
}

/// Every letter of the page's one paragraph with its look, by its byte in the paragraph's text.
fn read(h: &Harness<'static, PdfCraftApp>) -> Result<Paragraph, String> {
    let doc = h.state().session.get(h.state().views[0].id).ok_or("no document")?;
    let blocks: Vec<_> = doc.text_blocks(0).into_iter().filter(|b| !b.text.trim().is_empty()).collect();
    let [b] = blocks.as_slice() else {
        return Err(format!("one paragraph expected: {:?}", blocks.iter().map(|b| &b.text).collect::<Vec<_>>()));
    };
    let lines = doc.text_lines(0);
    let mut row: Vec<_> = b.lines.iter().filter_map(|i| lines.get(*i)).collect();
    row.sort_by(|a, b| a.rect[0].total_cmp(&b.rect[0]));
    let joined: String = row.iter().map(|l| l.text.as_str()).collect();
    if joined.replace(' ', "") != b.text.replace(' ', "") {
        return Err(format!("runs read {:?}, the paragraph {:?}", row.iter().map(|l| &l.text).collect::<Vec<_>>(), b.text));
    }
    let underlined = |at: usize| b.underlined_parts.iter().any(|r| r.contains(&at));
    let mut out = Vec::new();
    let text: Vec<(usize, char)> = b.text.char_indices().filter(|(_, c)| !c.is_whitespace()).collect();
    let mut letters = text.iter();
    for l in row {
        for c in l.text.chars().filter(|c| !c.is_whitespace()) {
            let Some(&(at, want)) = letters.next() else { return Err("more letters than the paragraph has".into()) };
            if want != c {
                return Err(format!("letter {c:?} read where {want:?} is"));
            }
            out.push((
                at,
                (
                    l.bold,
                    l.italic,
                    (l.size * 10.0).round() as i64,
                    l.color.map(|v| (v * 100.0).round() as i64),
                    underlined(at),
                    family_of(&l.base_font),
                ),
            ));
        }
    }
    Ok((b.text.clone(), out, b.rect))
}

/// The family a font name is, the standard ones too (which `like_font` leaves to the text's own).
fn family_of(base_font: &str) -> Option<FontFamily> {
    let name = base_font.rsplit('+').next().unwrap_or(base_font);
    FontFamily::like_font(base_font).or(if name.starts_with("Times") {
        Some(FontFamily::Times)
    } else if name.starts_with("Helvetica") {
        Some(FontFamily::Helvetica)
    } else {
        None
    })
}

fn sweep(family: FontFamily, seed: u64, steps: usize) {
    let _ = steps_with(family, Dice::Seed(seed), steps, format!("seed {seed}"));
}

/// Steps written out: each is [letters skipped, letters selected less one, what: 0 Bold, 1
/// Italic, 2 Underline, 3 a colour then which (0 Red, 1 Blue, 2 Black), 5 a size then which (0
/// 16 pt, 1 28 pt), 6 another font]. A letter here is where an arrow
/// key stops: "หนังสือสัญญา" is ห น ง ส อ ส ญ ญ า, then the space at 9 and "C" at 10.
fn scripted(family: FontFamily, steps: &[&[usize]]) -> Harness<'static, PdfCraftApp> {
    let dice = Dice::Script(steps.iter().flat_map(|s| s.iter().copied()).collect());
    steps_with(family, dice, steps.len(), "written out".into())
}

fn steps_with(family: FontFamily, mut dice: Dice, steps: usize, name: String) -> Harness<'static, PdfCraftApp> {
    let seed = name;
    let mut h = harness(page_in(family));
    assert!(h.state_mut().execute("edit.edit_text"));
    h.run_steps(4);
    let (text, mut want, _) = read(&h).unwrap_or_else(|e| panic!("to start: {e}"));
    assert_eq!(text, TEXT);
    assert!(want.iter().all(|(_, l)| l.5 == Some(family)), "to start, all {family:?}: {want:?}");
    let mut history = vec![format!("{family:?} {seed}")];
    for step in 0..steps {
        // A click on the page beside the text left Edit text & images: back into it, as a
        // person would.
        if h.state().quick_tool != pdfcraft_ui_egui::QuickTool::EditText {
            assert!(h.state_mut().execute("edit.edit_text"));
            h.run_steps(4);
        }
        let (_, _, rect) = read(&h).unwrap();
        let p = at(&h, rect[0] + 20.0, (rect[1] + rect[3]) / 2.0);
        press(&mut h, p, 2);
        h.key_press_modifiers(Modifiers::COMMAND, Key::Home);
        h.run_steps(1);
        let clusters = TEXT.chars().filter(|c| !matches!(u32::from(*c), 0x0E31 | 0x0E33..=0x0E3A | 0x0E47..=0x0E4E)).count();
        let skip = dice.next(clusters - 1);
        for _ in 0..skip {
            h.key_press(Key::ArrowRight);
            h.run_steps(1);
        }
        for _ in 0..1 + dice.next(6) {
            h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowRight);
            h.run_steps(1);
        }
        let Some(ed) = h.state().views[0].line_editor.clone() else { panic!("no paragraph open\n{}", history.join("\n")) };
        let Some(sel) = ed.selection.clone().filter(|r| r.start < r.end) else { panic!("nothing selected\n{}", history.join("\n")) };
        let picked: Vec<usize> = (0..want.len()).filter(|i| sel.contains(&want[*i].0)).collect();
        let all = |f: fn(&Look) -> bool| picked.iter().all(|i| f(&want[*i].1));
        // A space in the selection has a look of its own the page doesn't show: the panel's
        // button says what a press does then, as for a person.
        let spaced = ed.text.get(sel.clone()).is_some_and(|t| t.contains(char::is_whitespace));
        let what = match dice.next(7) {
            6 => {
                // Another font from the list: the other Thai family when this machine has one,
                // else Times for letters it draws.
                let thai = ed.text.get(sel.clone()).is_some_and(|t| t.chars().any(|c| ('\u{0E00}'..='\u{0E7F}').contains(&c)));
                let other = if family == FontFamily::Sarabun {
                    pdfcraft_fonts::installed_family_like("AngsanaUPC").map(FontFamily::Installed)
                } else {
                    Some(FontFamily::Sarabun)
                };
                let to = match other {
                    Some(f) if !picked.iter().all(|i| want[*i].1.5 == Some(f)) => f,
                    _ if !thai => FontFamily::Times,
                    _ => family,
                };
                h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Font").click();
                h.run_steps(3);
                // Typed into the list's search box, which has the caret, as a person finds a font.
                h.input_mut().events.push(egui::Event::Text(to.label().to_string()));
                h.run_steps(3);
                let nodes: Vec<_> =
                    h.query_all_by_label(to.label()).filter(|n| n.accesskit_node().role() != egui::accesskit::Role::TextInput).collect();
                nodes.last().expect("in the list").click();
                h.run_steps(3);
                picked.iter().for_each(|i| want[*i].1.5 = Some(to));
                format!("font {}", to.label())
            }
            0 => {
                let on = toggle(&h, "Bold", all(|l| l.0), &spaced, &history);
                h.get_by_label("Bold").click();
                picked.iter().for_each(|i| want[*i].1.0 = on);
                format!("Bold {on}")
            }
            1 => {
                let on = toggle(&h, "Italic", all(|l| l.1), &spaced, &history);
                h.get_by_label("Italic").click();
                picked.iter().for_each(|i| want[*i].1.1 = on);
                format!("Italic {on}")
            }
            2 => {
                let on = toggle(&h, "Underline", all(|l| l.4), &spaced, &history);
                h.get_by_label("Underline").click();
                picked.iter().for_each(|i| want[*i].1.4 = on);
                format!("Underline {on}")
            }
            3 | 4 => {
                let (name, rgb) = [("Red", [89, 13, 13]), ("Blue", [0, 47, 84]), ("Black", [0, 0, 0])][dice.next(3)];
                h.get_by_label("Colour").click();
                h.run_steps(3);
                h.get_by_label(name).click();
                picked.iter().for_each(|i| want[*i].1.3 = rgb);
                format!("colour {name}")
            }
            _ => {
                let size = [16, 28][dice.next(2)];
                h.get_by_label("Common font sizes").click();
                h.run_steps(3);
                h.get_by_label(&format!("{size} pt")).click();
                picked.iter().for_each(|i| want[*i].1.2 = size * 10);
                format!("size {size}")
            }
        };
        h.run_steps(6);
        history.push(format!("step {step}: {:?} {what}", ed.text.get(sel.clone()).unwrap_or("?")));
        // A click outside ends the editing.
        let out = at(&h, 300.0, 300.0);
        press(&mut h, out, 1);
        let (text, got, _) = read(&h).unwrap_or_else(|e| panic!("{e}\n{}", history.join("\n")));
        assert_eq!(text, TEXT, "the text\n{}", history.join("\n"));
        if let Some(k) = want.iter().zip(&got).position(|(a, b)| a != b) {
            panic!(
                "letter {:?} reads {:?}, wanted {:?}\n{}",
                TEXT.get(want[k].0..).and_then(|t| t.chars().next()),
                got[k].1,
                want[k].1,
                history.join("\n")
            );
        }
        want = got;
    }
    h
}

/// What a press of the panel's `label` button turns the selection to: off when the button shows
/// on. Without a space selected, it shows on exactly when every selected letter is.
fn toggle(h: &Harness<'static, PdfCraftApp>, label: &str, all: bool, spaced: &bool, history: &[String]) -> bool {
    let shown = h.get_by_label(label).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True);
    assert!(*spaced || shown == all, "{label} shows {shown}, the selected letters {all}\n{}", history.join("\n"));
    !shown
}

fn rounds() -> (u64, usize) {
    std::env::var("PDFCRAFT_FORMAT_SWEEP")
        .ok()
        .and_then(|v| v.split_once('x').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?))))
        .unwrap_or((2, 8))
}

fn run(family: FontFamily) {
    let (count, steps) = rounds();
    let only: Option<u64> = std::env::var("PDFCRAFT_FORMAT_SEED").ok().and_then(|v| v.parse().ok());
    for seed in (1..=count).filter(|s| only.is_none_or(|o| o == *s)) {
        sweep(family, seed, steps);
    }
}

#[test]
fn format_text_on_sarabun_page_text_does_as_asked() {
    if FontFamily::Sarabun.craft(true, true).is_none() {
        return; // built without craft-fonts
    }
    run(FontFamily::Sarabun);
}

/// The owner's font, on a machine that has it (Windows with its Thai fonts).
#[test]
fn format_text_on_angsana_upc_page_text_does_as_asked() {
    let Some(family) = pdfcraft_fonts::installed_family_like("AngsanaUPC") else { return };
    run(FontFamily::Installed(family));
}

/// " Sys" underlined after parts around it were coloured, sized and made bold, then "นั" made
/// bigger: the underline of "S" went
/// to the space before it, the line " S" read as one whose space the paragraph dropped.
#[test]
fn an_underline_after_a_space_stays_on_its_letters() {
    if FontFamily::Sarabun.craft(true, true).is_none() {
        return;
    }
    let _ = scripted(
        FontFamily::Sarabun,
        &[&[16, 5, 3, 1], &[7, 5, 5, 1], &[2, 0, 3, 0], &[12, 5, 3, 2], &[20, 3, 3, 0], &[23, 2, 0], &[18, 3, 2], &[1, 0, 5, 1]],
    );
}

/// Bold on " Com" with only "m" italic made "m" upright: the selection's mixed slant was sent as
/// upright for all of it.
#[test]
fn bold_on_a_part_keeps_its_italic_letters_italic() {
    if FontFamily::Sarabun.craft(true, true).is_none() {
        return;
    }
    let _ = scripted(FontFamily::Sarabun, &[&[12, 0, 1], &[9, 3, 0]]);
}

/// "C" put in another font, then Italic on "Compu": "C" went back to the paragraph's font, the
/// selection's one font sent for all of it (as the owner's "สัญ" turned Jasmine UPC).
#[test]
fn italic_on_a_part_in_two_fonts_keeps_each_font() {
    if FontFamily::Sarabun.craft(true, true).is_none() {
        return;
    }
    let _ = scripted(FontFamily::Sarabun, &[&[10, 0, 6], &[10, 4, 1]]);
}

/// The owner's steps (2026-12-11) on a page in Angsana UPC: "สัญ" made bold, then, opened again,
/// italic, stays Angsana UPC. The owner's file turned another family because its fonts were named
/// as Word names them ("ABCDEE+AngsanaUPC,Bold"), written back run together; a page made here has
/// no such names, so that is tested where names are written and read
/// (`an_embedded_face_keeps_its_name_readable`, `a_glued_font_name_still_names_its_family`).
/// Needs Angsana UPC installed.
#[test]
fn italic_after_bold_keeps_an_installed_font() {
    let Some(family) = pdfcraft_fonts::installed_family_like("AngsanaUPC") else { return };
    let _ = scripted(FontFamily::Installed(family), &[&[5, 1, 0], &[5, 1, 1]]);
}

/// The paragraph opened in Edit text with `len` letters selected after `skip` (as in [`scripted`]).
fn open_and_select(h: &mut Harness<'static, PdfCraftApp>, skip: usize, len: usize) {
    if h.state().quick_tool != pdfcraft_ui_egui::QuickTool::EditText {
        assert!(h.state_mut().execute("edit.edit_text"));
        h.run_steps(4);
    }
    let rect = read(h).unwrap().2;
    let p = at(h, rect[0] + 20.0, (rect[1] + rect[3]) / 2.0);
    press(h, p, 2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Home);
    h.run_steps(1);
    for _ in 0..skip {
        h.key_press(Key::ArrowRight);
        h.run_steps(1);
    }
    for _ in 0..len {
        h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowRight);
        h.run_steps(1);
    }
}

/// Resting the pointer on a font under "Fonts in this file" previews it on the selection, as a
/// font of the list below does (the owner, 2026-12-11: hovering a font gave no preview; the
/// file's fonts, which the list shows first, previewed nothing).
#[test]
fn a_font_of_the_file_under_the_pointer_is_previewed() {
    if FontFamily::Sarabun.craft(true, true).is_none() {
        return;
    }
    let _gpu = crate::gpu();
    // "Computer" put in another font: the file then has TH Sarabun PSK and that font.
    let mut h = scripted(FontFamily::Sarabun, &[&[10, 7, 6]]);
    open_and_select(&mut h, 10, 8);
    crate::support::wait_until(&mut h, "the page drawn", |app| !app.render_pending());
    let rect = read(&h).unwrap().2;
    let (a, b) = (at(&h, rect[0], rect[3]), at(&h, rect[2], rect[1]));
    let area = egui::Rect::from_two_pos(a, b).expand(4.0);
    let shot = |h: &mut Harness<'static, PdfCraftApp>| {
        let pixels = h.render().unwrap();
        (area.top() as u32..area.bottom() as u32)
            .flat_map(|y| (area.left() as u32..area.right() as u32).map(move |x| (x, y)))
            .map(|(x, y)| pixels.get_pixel_checked(x, y).map_or(0, |p| p.0[0]))
            .collect::<Vec<u8>>()
    };
    let tick = |h: &mut Harness<'static, PdfCraftApp>| {
        let now = h.input().time.unwrap_or(0.0);
        h.input_mut().time = Some(now + 0.1);
        h.run_steps(1);
    };
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Font").click();
    h.run_steps(3);
    let before = shot(&mut h);
    // The file's fonts come first: the first "TH Sarabun PSK" is the file's.
    let entry = h.query_all_by_label("TH Sarabun PSK").next().expect("the file's font").rect();
    h.hover_at(entry.center());
    for _ in 0..6 {
        tick(&mut h);
    }
    // The change is made on a copy on a thread of its own (Thai edition), then drawn.
    let mut changed = 0;
    for _ in 0..250 {
        let during = shot(&mut h);
        changed = before.iter().zip(&during).filter(|(x, y)| x.abs_diff(**y) > 60).count();
        if changed > 30 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
        tick(&mut h);
    }
    assert!(changed > 30, "the selection previews the file's font under the pointer ({changed} pixels changed)");
}
