//! Thai edition: the cursors MaewPDF draws itself. Until the user sets a size or a colour in
//! Preferences ▸ Appearance (`crate::cursor_style`), every cursor is Windows' own: its shape, size
//! and colour (the owner's decision, 2026-12-23). Once one is set, every cursor over the window is
//! drawn here in it: the arrow, the pointing hand, the I-beam, the crosshair, the resize arrows and
//! the rest. Outside the window they are always Windows' own.
//!
//! Setting a colour is also the way out for a Windows cursor scheme whose white crosshair or I-beam
//! is lost on white paper (users' reports, 2026-11-24 and 2026-12-22): a cursor drawn here has an
//! edge that shows on paper and on dark pages alike.
//!
//! The page modules still claim `CursorIcon::Crosshair` or `Text` (`page_cursor`); once the frame is
//! drawn, the cursor the app is about to show is hidden and this one drawn at the pointer instead.
//! The desktop app turns it on (`PdfCraftApp::own_crosshair`); tests see the system cursor. The
//! shapes are MaewPDF's, drawn from lines, triangles and rounded bars.

use crate::cursor_style::CursorStyle;
use egui::{CursorIcon, Id, LayerId, Order, Pos2, Shape, Stroke, Vec2, vec2};

/// How far each arm of the crosshair reaches from the centre, and the gap left at the centre, in
/// points.
const ARM: f32 = 11.0;
const GAP: f32 = 2.0;
/// Half the I-beam's height, and how far each serif reaches to a side, in points.
const BEAM: f32 = 9.0;
const SERIF: f32 = 3.5;

/// A piece of a cursor, in points from the pointer.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Part {
    /// A thin line, as thin at every size.
    Line([Vec2; 2]),
    /// A bar with round ends, this wide.
    Bar([Vec2; 2], f32),
    /// A filled convex shape.
    Solid(Vec<Vec2>),
    /// A thin line in the edge's colour over the rest: between the fingers of a hand.
    Cut([Vec2; 2]),
}

impl Part {
    fn scaled(self, k: f32) -> Self {
        match self {
            Part::Line(l) => Part::Line(l.map(|p| p * k)),
            Part::Bar(l, width) => Part::Bar(l.map(|p| p * k), width * k),
            Part::Solid(points) => Part::Solid(points.into_iter().map(|p| p * k).collect()),
            Part::Cut(l) => Part::Cut(l.map(|p| p * k)),
        }
    }

    /// How far right of the pointer and below it the piece reaches.
    fn reach(&self) -> Vec2 {
        let (points, out): (&[Vec2], f32) = match self {
            Part::Line(l) | Part::Cut(l) => (l, 0.0),
            Part::Bar(l, width) => (l, width / 2.0),
            Part::Solid(points) => (points, 0.0),
        };
        points.iter().fold(Vec2::ZERO, |far, p| far.max(*p + Vec2::splat(out)))
    }
}

/// The crosshair, `scale` times its usual size.
pub(crate) fn crosshair(scale: f32) -> Vec<Part> {
    [vec2(1.0, 0.0), vec2(-1.0, 0.0), vec2(0.0, 1.0), vec2(0.0, -1.0)].map(|d| Part::Line([d * GAP * scale, d * ARM * scale])).to_vec()
}

/// The I-beam, with the pointer at its middle, `scale` times its usual size.
pub(crate) fn i_beam(scale: f32) -> Vec<Part> {
    let (beam, serif) = (BEAM * scale, SERIF * scale);
    [[vec2(0.0, -beam), vec2(0.0, beam)], [vec2(-serif, -beam), vec2(serif, -beam)], [vec2(-serif, beam), vec2(serif, beam)]].map(Part::Line).to_vec()
}

/// The arrow, its tip at the pointer: a head in two halves, and a tail.
fn arrow() -> Vec<Part> {
    let notch = vec2(4.0, 12.6);
    vec![
        Part::Solid(vec![Vec2::ZERO, notch, vec2(0.0, 16.4)]),
        Part::Solid(vec![Vec2::ZERO, vec2(11.6, 11.8), notch]),
        // Over the seam between the halves.
        Part::Solid(vec![Vec2::ZERO, vec2(6.0, 11.6), vec2(2.2, 13.0)]),
        Part::Solid(vec![vec2(3.4, 11.6), vec2(6.2, 10.6), vec2(9.0, 17.2), vec2(6.2, 18.4)]),
    ]
}

/// The pointing hand, the tip of its finger at the pointer.
fn pointing_hand() -> Vec<Part> {
    vec![
        Part::Bar([vec2(0.0, 1.8), vec2(0.0, 13.0)], 3.6),
        Part::Bar([vec2(3.6, 8.6), vec2(3.6, 14.0)], 3.6),
        Part::Bar([vec2(7.0, 9.4), vec2(7.0, 14.0)], 3.6),
        Part::Bar([vec2(10.2, 10.6), vec2(10.2, 15.0)], 3.4),
        Part::Bar([vec2(-4.4, 11.6), vec2(0.4, 17.0)], 3.4),
        Part::Solid(vec![vec2(-1.8, 12.0), vec2(11.9, 12.0), vec2(11.9, 16.4), vec2(9.8, 21.0), vec2(1.4, 21.0), vec2(-1.6, 17.0)]),
        Part::Cut([vec2(1.8, 8.8), vec2(1.8, 13.6)]),
        Part::Cut([vec2(5.3, 9.6), vec2(5.3, 13.6)]),
        Part::Cut([vec2(8.6, 10.6), vec2(8.6, 13.6)]),
    ]
}

/// The hand that moves the page, the pointer in its palm: open, or closed while it holds.
fn hand(closed: bool) -> Vec<Part> {
    // How far up each finger reaches.
    let up = if closed { [-4.4, -5.2, -5.0, -3.8] } else { [-8.0, -10.0, -9.4, -7.0] };
    let across = [-4.6, -1.2, 2.2, 5.4];
    let mut parts: Vec<Part> = across.into_iter().zip(up).map(|(x, y)| Part::Bar([vec2(x, y), vec2(x, 2.0)], 3.4)).collect();
    parts.push(Part::Bar([if closed { vec2(-6.6, 1.0) } else { vec2(-8.8, -0.6) }, vec2(-3.6, 5.0)], 3.4));
    parts.push(Part::Solid(vec![vec2(-6.2, 0.0), vec2(7.1, 0.0), vec2(7.1, 4.4), vec2(5.0, 9.0), vec2(-3.0, 9.0), vec2(-6.0, 5.0)]));
    parts.extend([-2.9, 0.5, 3.8].map(|x| Part::Cut([vec2(x, if closed { -3.8 } else { -6.4 }), vec2(x, 1.0)])));
    parts
}

/// An arrow with a head at both ends, along `along` (a unit vector), `half` long to each side.
fn double_arrow(along: Vec2, half: f32) -> Vec<Part> {
    let head = |d: Vec2| {
        let (tip, back) = (d * half, d * (half - 4.6));
        Part::Solid(vec![tip, back + d.rot90() * 4.0, back - d.rot90() * 4.0])
    };
    vec![Part::Bar([along * -(half - 4.0), along * (half - 4.0)], 1.8), head(along), head(-along)]
}

/// The pieces of `icon`, `scale` times its usual size; `None` for a cursor left to the system.
pub(crate) fn shape(icon: CursorIcon, scale: f32) -> Option<Vec<Part>> {
    let slant = std::f32::consts::FRAC_1_SQRT_2;
    let badge = vec2(14.6, 16.0);
    let parts = match icon {
        CursorIcon::Crosshair => return Some(crosshair(scale)),
        CursorIcon::Text => return Some(i_beam(scale)),
        CursorIcon::Default => arrow(),
        CursorIcon::PointingHand => pointing_hand(),
        CursorIcon::Grab => hand(false),
        CursorIcon::Grabbing => hand(true),
        CursorIcon::Move | CursorIcon::AllScroll => {
            let mut parts = double_arrow(vec2(1.0, 0.0), 11.0);
            parts.extend(double_arrow(vec2(0.0, 1.0), 11.0));
            parts
        }
        CursorIcon::ResizeHorizontal | CursorIcon::ResizeEast | CursorIcon::ResizeWest | CursorIcon::ResizeColumn => {
            double_arrow(vec2(1.0, 0.0), 11.0)
        }
        CursorIcon::ResizeVertical | CursorIcon::ResizeNorth | CursorIcon::ResizeSouth | CursorIcon::ResizeRow => double_arrow(vec2(0.0, 1.0), 11.0),
        CursorIcon::ResizeNwSe | CursorIcon::ResizeNorthWest | CursorIcon::ResizeSouthEast => double_arrow(vec2(slant, slant), 11.0),
        CursorIcon::ResizeNeSw | CursorIcon::ResizeNorthEast | CursorIcon::ResizeSouthWest => double_arrow(vec2(slant, -slant), 11.0),
        CursorIcon::Copy => {
            let mut parts = arrow();
            parts.push(Part::Bar([badge - vec2(3.6, 0.0), badge + vec2(3.6, 0.0)], 1.8));
            parts.push(Part::Bar([badge - vec2(0.0, 3.6), badge + vec2(0.0, 3.6)], 1.8));
            parts
        }
        CursorIcon::Help => {
            let mut parts = arrow();
            let hook = [(-2.8, -4.4), (-1.4, -6.2), (1.2, -6.2), (2.8, -4.4), (2.2, -2.2), (0.0, -0.6), (0.0, 1.2)].map(|(x, y)| badge + vec2(x, y));
            parts.extend(hook.windows(2).filter_map(|p| Some(Part::Bar([*p.first()?, *p.get(1)?], 1.8))));
            parts.push(Part::Bar([badge + vec2(0.0, 4.2); 2], 2.0));
            parts
        }
        CursorIcon::NotAllowed | CursorIcon::NoDrop => {
            let on = |i: i32| Vec2::angled(std::f32::consts::TAU * i as f32 / 24.0) * 8.6;
            let mut parts: Vec<Part> = (0..24).map(|i| Part::Bar([on(i), on(i + 1)], 2.4)).collect();
            parts.push(Part::Bar([on(15), on(3)], 2.4));
            parts
        }
        _ => return None,
    };
    Some(parts.into_iter().map(|p| p.scaled(scale)).collect())
}

/// Draws a cursor's `parts` at `at`, in `ink` over its edge.
pub(crate) fn paint(painter: &egui::Painter, at: Pos2, parts: &[Part], ink: egui::Color32) {
    // Whole pixels, so the 1-pixel line is sharp.
    let ppp = painter.ctx().pixels_per_point();
    let snap = |p: Pos2| Pos2::new((p.x * ppp).round() / ppp + 0.5 / ppp, (p.y * ppp).round() / ppp + 0.5 / ppp);
    let c = snap(at);
    // The edge under every piece first, so no piece's edge covers another.
    let edge = 3.0 / ppp.max(1.0) + 1.0;
    for (line, grow, colour) in [(edge, 1.2, CursorStyle::edge(ink)), (1.5, 0.0, ink)] {
        for part in parts {
            match part {
                Part::Line([from, to]) => {
                    painter.line_segment([c + *from, c + *to], Stroke::new(line, colour));
                }
                Part::Bar([from, to], width) => {
                    let width = width + 2.0 * grow;
                    painter.line_segment([c + *from, c + *to], Stroke::new(width, colour));
                    painter.circle_filled(c + *from, width / 2.0, colour);
                    painter.circle_filled(c + *to, width / 2.0, colour);
                }
                // Its sides drawn as bars: a stroke round the shape runs out to a spike at a sharp tip.
                Part::Solid(points) => {
                    let points: Vec<Pos2> = points.iter().map(|p| c + *p).collect();
                    let width = 0.6 + 2.0 * grow;
                    for (from, to) in points.iter().zip(points.iter().cycle().skip(1)) {
                        painter.line_segment([*from, *to], Stroke::new(width, colour));
                        painter.circle_filled(*from, width / 2.0, colour);
                    }
                    painter.add(Shape::convex_polygon(points, colour, Stroke::NONE));
                }
                Part::Cut(_) => {}
            }
        }
    }
    for part in parts {
        if let Part::Cut([from, to]) = part {
            painter.line_segment([c + *from, c + *to], Stroke::new(0.8, CursorStyle::edge(ink)));
        }
    }
}

impl crate::PdfCraftApp {
    /// After the frame: once the user has set a size or a colour, the cursor about to be shown is
    /// drawn by the app instead (module notes).
    pub(crate) fn draw_own_cursor(&self, ctx: &egui::Context) {
        if !self.own_crosshair {
            return;
        }
        let icon = ctx.output(|o| o.cursor_icon);
        // The user's own size, or as large as the cursor they chose in Windows.
        let scale = self.cursor_style.own_scale().unwrap_or_else(|| crate::widgets::pointer_scale(ctx));
        let ours = self.cursor_style != CursorStyle::default();
        let Some(parts) = ours.then(|| shape(icon, scale)).flatten() else {
            return crate::widgets::set_drawn_cursor(ctx, 0.0, Vec2::ZERO);
        };
        crate::widgets::set_drawn_cursor(ctx, scale, parts.iter().fold(Vec2::ZERO, |far, p| far.max(p.reach())));
        // A finger on the screen has no cursor.
        let Some(at) = ctx.pointer_hover_pos().filter(|_| !ctx.input(|i| i.any_touches())) else { return };
        ctx.set_cursor_icon(CursorIcon::None);
        let painter = ctx.layer_painter(LayerId::new(Order::Tooltip, Id::unique("maewpdf-crosshair")));
        paint(&painter, at, &parts, self.cursor_style.ink(icon, crate::widgets::pointer_colour()));
    }
}

#[cfg(test)]
mod tests {
    use super::CursorStyle;
    use crate::PdfCraftApp;

    /// Until the user sets a size or a colour every cursor is Windows' own; then each is hidden and
    /// drawn by the app. Off (as in tests), the cursor is left as it is.
    #[test]
    fn cursors_are_windows_own_until_the_user_sets_one() {
        let ctx = egui::Context::default();
        let frame = |app: &PdfCraftApp, icon: egui::CursorIcon| {
            let mut input = egui::RawInput::default();
            input.events.push(egui::Event::PointerMoved(egui::pos2(50.0, 50.0)));
            let mut out = ctx.run_ui(input, |ui| {
                ui.ctx().set_cursor_icon(icon);
                app.draw_own_cursor(ui.ctx());
            });
            // An input-only test has no renderer to take the font texture.
            out.textures_delta.clear();
            out.platform_output.cursor_icon
        };
        let mut app = PdfCraftApp::new();
        app.own_crosshair = true;
        for icon in egui::CursorIcon::ALL {
            assert_eq!(frame(&app, icon), icon, "nothing set: {icon:?} is the system's");
        }
        // A size or a colour of the user's own is every cursor's over the window; a hidden one stays hidden.
        for (key, value, back) in [("cursor-size", "120", "system"), ("cursor-colour", "#00FF55", "system")] {
            app.set_option(key, value).unwrap();
            for icon in egui::CursorIcon::ALL {
                if super::shape(icon, 1.0).is_some() {
                    assert_eq!(frame(&app, icon), egui::CursorIcon::None, "{icon:?} with {key}={value}");
                } else {
                    assert_eq!(frame(&app, icon), icon, "{icon:?} is left as it is");
                }
            }
            for icon in [egui::CursorIcon::Default, egui::CursorIcon::PointingHand, egui::CursorIcon::Move, egui::CursorIcon::Grab] {
                assert!(super::shape(icon, 1.0).is_some(), "{icon:?}");
            }
            app.set_option(key, back).unwrap();
            for icon in egui::CursorIcon::ALL {
                assert_eq!(frame(&app, icon), icon, "back to the system's {icon:?}");
            }
        }
        app.set_option("cursor-colour", "#00FF55").unwrap();
        app.own_crosshair = false;
        assert_eq!(frame(&app, egui::CursorIcon::Text), egui::CursorIcon::Text, "off, it is the system's");
    }

    /// The user's size and colour are what is drawn; the one not set is Windows' own.
    #[test]
    fn the_cursor_is_drawn_in_the_size_and_colour_the_user_set() {
        let ctx = egui::Context::default();
        // The widest reach of the drawn lines, and the colour of the last (the ink, over its edge).
        let drawn = |app: &PdfCraftApp, icon: egui::CursorIcon| {
            let mut input = egui::RawInput::default();
            input.events.push(egui::Event::PointerMoved(egui::pos2(200.0, 200.0)));
            let mut out = ctx.run_ui(input, |ui| {
                ui.ctx().set_cursor_icon(icon);
                app.draw_own_cursor(ui.ctx());
            });
            out.textures_delta.clear();
            let lines: Vec<_> = out
                .shapes
                .iter()
                .filter_map(|s| if let egui::Shape::LineSegment { points, stroke } = &s.shape { Some((*points, stroke.color)) } else { None })
                .collect();
            let ys = lines.iter().flat_map(|(p, _)| [p[0].y, p[1].y]);
            let height = ys.clone().fold(f32::MIN, f32::max) - ys.fold(f32::MAX, f32::min);
            (height, lines.last().expect("drawn").1)
        };
        let mut app = PdfCraftApp::new();
        app.own_crosshair = true;
        let system = 18.0 * crate::widgets::pointer_scale(&ctx);
        app.set_option("cursor-colour", "#D92D20").unwrap();
        let (height, _) = drawn(&app, egui::CursorIcon::Text);
        assert!((height - system).abs() < 0.1, "as large as Windows' cursor: {height}, not {system}");
        app.set_option("cursor-colour", "system").unwrap();
        app.set_option("cursor-size", "250").unwrap();
        let (_, colour) = drawn(&app, egui::CursorIcon::Text);
        assert_eq!(colour, CursorStyle::default().ink(egui::CursorIcon::Text, crate::widgets::pointer_colour()), "in Windows' colour");
        app.set_option("cursor-colour", "#D92D20").unwrap();
        for (icon, usual) in [(egui::CursorIcon::Text, 18.0), (egui::CursorIcon::Crosshair, 22.0)] {
            let (height, colour) = drawn(&app, icon);
            assert!((height - usual * 2.5).abs() < 0.1, "{icon:?}: {height}");
            assert_eq!(colour, egui::Color32::from_rgb(0xD9, 0x2D, 0x20));
        }
        // Kept across launches, and back to Windows' size on request.
        let mut again = PdfCraftApp::new();
        again.restore(&app.persist());
        assert_eq!(again.cursor_style, app.cursor_style);
        again.set_option("cursor-size", "system").unwrap();
        again.set_option("cursor-colour", "system").unwrap();
        assert_eq!(again.cursor_style, CursorStyle::default());
        assert!(again.set_option("cursor-size", "5000").is_err() && again.set_option("cursor-colour", "red").is_err());
        // A settings file from an earlier version has none: as it comes.
        again.restore("{}");
        assert_eq!(PdfCraftApp::new().cursor_style, CursorStyle::default());
    }
}
