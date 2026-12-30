//! Thai edition: the cat pattern of the coloured themes, a few paw prints, a pair of ears and the
//! edition's cat. It is decoration only: painted, never a control, never on or around a page, and
//! left out where there is no free room for it. Light and Dark never carry it, and
//! `PdfCraftApp::cat_pattern` turns it off.

use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, Ui, Vec2, pos2, vec2};

use crate::theme::{Tokens, contrast};

/// The pads of a paw print as (centre, radii), in a box one unit wide around the origin.
const PADS: [(Vec2, Vec2); 7] = [
    (vec2(0.0, 0.15), vec2(0.2125, 0.175)),
    (vec2(-0.15, 0.225), vec2(0.1125, 0.1375)),
    (vec2(0.15, 0.225), vec2(0.1125, 0.1375)),
    (vec2(-0.3125, -0.0375), vec2(0.0875, 0.125)),
    (vec2(-0.119, -0.225), vec2(0.094, 0.1375)),
    (vec2(0.119, -0.225), vec2(0.094, 0.1375)),
    (vec2(0.3125, -0.0375), vec2(0.0875, 0.125)),
];

/// The room below a list in the left panel its prints need.
const SIDEBAR_ROOM: f32 = 146.0;
/// The cat in the recommended tools, and the prints that lead to it.
const CAT_HEIGHT: f32 = 108.0;
const CAT_WIDTH: f32 = 70.0;
const TRAIL_WIDTH: f32 = 162.0;

/// How much of the ink shows, over `t`'s surfaces: faint behind text, clearer on free room.
#[derive(Clone, Copy)]
enum Strength {
    Behind,
    Free,
}

/// A print's colour on `surface`. Opaque, because the pads overlap. Behind text it is as clear as
/// the faintest text allows (WCAG AA, 4.5:1).
fn ink(t: &Tokens, surface: Color32, strength: Strength) -> Color32 {
    let (ink, base) = if t.dark() { (t.quick_action, 0.20) } else { (t.accent_text, 0.15) };
    match strength {
        Strength::Free => surface.lerp_to_gamma(ink, base * 1.25),
        Strength::Behind => (0..=6)
            .rev()
            .map(|tenth| surface.lerp_to_gamma(ink, base * tenth as f32 * 0.1))
            .find(|color| contrast(t.text_faint, *color) >= 4.5)
            .unwrap_or(surface),
    }
}

/// A paw print `size` wide around `center`, turned clockwise by `degrees`.
fn paw(painter: &Painter, center: Pos2, size: f32, degrees: f32, color: Color32) {
    let turn = egui::emath::Rot2::from_angle(degrees.to_radians());
    let steps = if size > 120.0 { 48 } else { 24 };
    for (middle, radii) in PADS {
        let points = (0..steps)
            .map(|i| {
                let (sin, cos) = (i as f32 / steps as f32 * std::f32::consts::TAU).sin_cos();
                center + turn * ((middle + vec2(cos * radii.x, sin * radii.y)) * size)
            })
            .collect();
        painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
    }
}

/// One large, faint print at the foot of the Home page, behind everything on it.
pub(crate) fn home_background(ui: &Ui, t: &Tokens) {
    let area = ui.max_rect();
    if area.width() < 760.0 || area.height() < 420.0 {
        return;
    }
    paw(&ui.painter_at(area), pos2(area.right() - 329.0, area.bottom() - 85.0), 260.0, 14.0, ink(t, t.pasteboard, Strength::Behind));
}

/// A pair of ears standing on the top edge of `card`, clear of the text that ends at `text_right`.
pub(crate) fn ears(ui: &Ui, t: &Tokens, card: Rect, text_right: f32) {
    let left = card.right() - 133.0;
    if text_right + 16.0 > left {
        return;
    }
    let inner = t.card.lerp_to_gamma(if t.dark() { t.quick_action } else { t.accent_text }, 0.5);
    // Each ear leans outwards; the second is the first mirrored.
    for (x, flip) in [(left, 1.0), (left + 100.0, -1.0)] {
        let at = |dx: f32, up: f32| pos2(x + dx * flip, card.top() + 1.5 - up);
        let outline = [at(1.0, 0.0), at(7.0, 29.0), at(38.0, 0.0)];
        ui.painter().add(Shape::convex_polygon(outline.to_vec(), t.card, Stroke::NONE));
        ui.painter().add(Shape::line(outline.to_vec(), Stroke::new(1.0, t.border)));
        ui.painter().add(Shape::convex_polygon(vec![at(7.0, 1.5), at(10.0, 20.0), at(21.0, 1.5)], inner, Stroke::NONE));
    }
}

/// The cat on the lower edge of the recommended tools' card, with three small prints leading to
/// it, in the room right of `last`, the last card in the row. `right` ends that room.
pub(crate) fn cat_with_trail(ui: &Ui, t: &Tokens, last: Rect, right: f32, floor: f32) {
    let room = right - last.right();
    if room < CAT_WIDTH + 24.0 {
        return;
    }
    let cat = Rect::from_min_size(pos2(right - CAT_WIDTH - 12.0, floor - CAT_HEIGHT), vec2(CAT_WIDTH, CAT_HEIGHT));
    if room >= CAT_WIDTH + TRAIL_WIDTH + 24.0 {
        let color = ink(t, t.card, Strength::Free);
        for (back, up, turn) in [(127.0, 26.0, 75.0), (77.0, 46.0, 105.0), (27.0, 26.0, 75.0)] {
            paw(ui.painter(), pos2(cat.left() - back, floor - up), 27.0, turn, color);
        }
    }
    // The black cat would sink into a dark card without a thin light edge.
    let rim = t.dark().then(|| t.quick_action.lerp_to_gamma(Color32::WHITE, 0.45));
    crate::paint_cat(ui, cat, rim);
}

/// Four prints under the list of a page of the left panel, when the pattern is `on`, the theme is
/// coloured and the list leaves room for them. Every page of the panel ends with this.
pub(crate) fn sidebar<R>(ui: &Ui, t: &Tokens, on: bool, list: &egui::scroll_area::ScrollAreaOutput<R>) {
    prints(ui, t, on, list.inner_rect, list.content_size.y);
}

/// [`sidebar`] for a page with only a message on it: the prints go in the room below that, which
/// the page then takes up.
pub(crate) fn sidebar_rest(ui: &mut Ui, t: &Tokens, on: bool) {
    let (_, rest) = ui.allocate_space(ui.available_size());
    prints(ui, t, on, rest, 0.0);
}

fn prints(ui: &Ui, t: &Tokens, on: bool, area: Rect, used: f32) {
    if !on || !t.kind.coloured() || area.height() - used < SIDEBAR_ROOM {
        return;
    }
    let color = ink(t, t.panel, Strength::Free);
    let painter = ui.painter_at(area);
    for (across, up, turn) in [(0.18, 92.5, 20.0), (0.405, 42.5, 5.0), (0.65, 87.5, 20.0), (0.875, 37.5, 5.0)] {
        paw(&painter, pos2(area.left() + area.width() * across, area.bottom() - up), 55.0, turn, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{THEME_CHOICES, ThemeKind};
    use crate::{LeftPanel, PdfCraftApp};

    /// The filled polygons painted by a whole app in `theme`, `size` large.
    fn polygons(theme: &str, pattern: bool, size: Vec2) -> usize {
        polygons_on(LeftPanel::AllTools, theme, pattern, size)
    }

    /// [`polygons`] with `page` in the left panel.
    fn polygons_on(page: LeftPanel, theme: &str, pattern: bool, size: Vec2) -> usize {
        crate::i18n::set_current(crate::i18n::Lang::EN);
        let mut app = PdfCraftApp::new();
        app.set_option("language", "en").unwrap();
        app.set_option("theme", theme).unwrap();
        app.set_option("cat-pattern", if pattern { "true" } else { "false" }).unwrap();
        app.left = page;
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::theme::font_definitions());
        crate::theme::apply(&ctx, app.theme);
        let mut count = 0;
        // The panel's height settles over the first frames.
        for _ in 0..3 {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)), ..Default::default() };
            let output = ctx.run_ui(input, |ui| {
                egui::Panel::left("tools").exact_size(270.0).show(ui, |ui| crate::panels::left_panel(&mut app, ui));
                egui::CentralPanel::default().show(ui, |ui| crate::home::show(&mut app, ui));
            });
            count = output.shapes.iter().filter(|s| matches!(&s.shape, Shape::Path(p) if p.closed && p.fill != Color32::TRANSPARENT)).count();
            output.drop_without_applying_deltas();
        }
        count
    }

    const PRINT: usize = PADS.len();
    /// Two ears of an outline and an inside each.
    const EARS: usize = 4;

    #[test]
    fn the_pattern_is_only_in_the_coloured_themes_and_can_be_turned_off() {
        let size = vec2(1440.0, 900.0);
        for choice in &THEME_CHOICES {
            let plain = polygons(choice.option, false, size);
            let coloured = choice.preference.resolve(None, ThemeKind::Light).coloured();
            // One large print, three in the trail and four under the tools.
            let expected = if coloured { 8 * PRINT + EARS } else { 0 };
            assert_eq!(polygons(choice.option, true, size) - plain, expected, "{}", choice.option);
        }
    }

    /// Every page of the left panel ends with the same four prints as All tools, in every coloured
    /// theme and in no other.
    #[test]
    fn every_page_of_the_left_panel_has_the_prints() {
        let tall = vec2(1440.0, 2000.0);
        let tools = pdfcraft_engine::catalog::TOOL_GROUPS.iter().map(|g| LeftPanel::Tool(g.id));
        for page in tools.chain([LeftPanel::CalculationOrder]) {
            for choice in &THEME_CHOICES {
                let coloured = choice.preference.resolve(None, ThemeKind::Light).coloured();
                let added = polygons_on(page, choice.option, true, tall) - polygons_on(page, choice.option, false, tall);
                assert_eq!(added, if coloured { 8 * PRINT + EARS } else { 0 }, "{page:?} in {}", choice.option);
            }
        }
    }

    /// No print lies over the tool list, however low the window is.
    #[test]
    fn a_low_window_has_no_prints_under_the_tools() {
        let low = vec2(1440.0, 640.0);
        assert_eq!(polygons("ginger", true, low) - polygons("ginger", false, low), 4 * PRINT + EARS);
    }

    /// Text that scrolls over the large print still meets WCAG AA.
    #[test]
    fn text_reads_over_the_large_print() {
        for kind in ThemeKind::ALL.into_iter().filter(|k| k.coloured()) {
            let t = Tokens::for_kind(kind);
            let print = ink(&t, t.pasteboard, Strength::Behind);
            assert_ne!(print, t.pasteboard, "{kind:?}: the print still shows");
            for (name, color) in [("text", t.text), ("text_muted", t.text_muted), ("text_faint", t.text_faint)] {
                let r = contrast(color, print);
                assert!(r >= 4.5, "{kind:?} {name}: {r:.2}:1");
            }
        }
    }
}
