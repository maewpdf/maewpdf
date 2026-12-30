//! View ▸ Zoom ▸ Magnifying glass (MaewPDF): a round lens that follows the pointer and shows the
//! page under it enlarged, without moving the page. A click changes the power. With the cat
//! pattern on, the lens is the large pad of a paw print.

use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, TextureHandle, pos2, vec2};
use pdfcraft_render::{Tile, device_pixels};

use super::cache::scale_tag;
use crate::canvas::{DocView, PageXform};
use crate::page_cursor::Layer;
use crate::page_pointer::PagePointer;
use crate::theme::{self, Tokens};

/// The lens's radius, in points on screen.
const RADIUS: f32 = 105.0;
/// How much it enlarges; a click takes the next.
const POWERS: [f32; 3] = [2.0, 3.0, 4.0];
/// The sharpest raster asked for, in device pixels per PDF point: beyond it the lens stretches.
const MAX_SCALE: f32 = 96.0;
/// Device-pixel side of the pieces of page the lens asks for. A few lens widths across, so moving
/// it about asks for a new one now and then rather than on every move.
const PIECE: u32 = 1024;

/// The lens of a view.
#[derive(Default)]
pub(crate) struct Loupe {
    power: usize,
    /// Where it is this frame: the page, its place on screen, and the lens's centre.
    at: Option<(usize, PageXform, Pos2)>,
    /// The scale and tag of the pieces it shows; they aren't the page's own tiles.
    pieces: Option<(f32, u64)>,
}

impl Loupe {
    pub(crate) fn tag(&self) -> Option<u64> {
        self.pieces.map(|(_, tag)| tag)
    }

    pub(crate) fn power(&self) -> f32 {
        POWERS.get(self.power).copied().unwrap_or(POWERS[0])
    }
}

/// A new frame: nothing under the lens yet. Putting it away (`active` is false) lets its pieces go.
pub(crate) fn begin_frame(view: &mut DocView, active: bool) {
    view.loupe.at = None;
    if !active && let Some((_, tag)) = view.loupe.pieces.take() {
        view.tiles.retain(|key, _| key.1 != tag);
        view.stale_tiles.retain(|key| key.1 != tag);
    }
}

/// What a page's lens needs rendered: (page, scale, tag, piece).
pub(crate) type Wanted = (usize, f32, u64, Option<Tile>);

/// Follow the pointer over `page`, and ask for the pieces of it the lens shows. `scale` is the
/// page's own, in device pixels per point; `ppp` is the screen's.
#[allow(clippy::too_many_arguments)]
pub(crate) fn page_input(
    resp: &egui::Response,
    xf: &PageXform,
    ptr: &PagePointer,
    page: usize,
    free: bool,
    view: &mut DocView,
    (scale, ppp): (f32, f32),
    max_side: usize,
) -> Vec<Wanted> {
    let Some(at) = ptr.pos.filter(|p| xf.rect.contains(*p)) else { return Vec::new() };
    if free && resp.clicked() {
        view.loupe.power = (view.loupe.power + 1) % POWERS.len();
    }
    // The lens stands where the arrow would.
    view.cursor.claim(Layer::Drag, egui::CursorIcon::None);
    view.loupe.at = Some((page, *xf, at));
    let sharp = (scale * view.loupe.power()).min(MAX_SCALE.max(scale));
    if !sharp.is_finite() || sharp <= 0.0 {
        return Vec::new();
    }
    let tag = scale_tag(sharp);
    if let Some((_, old)) = view.loupe.pieces.filter(|(_, old)| *old != tag) {
        view.tiles.retain(|key, _| key.1 != old);
        view.stale_tiles.retain(|key| key.1 != old);
    }
    view.loupe.pieces = Some((sharp, tag));
    let (w, h) = (device_pixels(xf.pw, sharp), device_pixels(xf.ph, sharp));
    let side = PIECE.max((RADIUS * 2.0 * ppp) as u32).min(max_side.min(4096) as u32).max(64);
    pieces_under(xf, at, view.loupe.power(), (w, h), side).into_iter().map(|t| (page, sharp, tag, Some(t))).collect()
}

/// The part of the page the lens shows, `(u0, v0, u1, v1)` in shares of the page.
fn shown(xf: &PageXform, at: Pos2, power: f32) -> (f32, f32, f32, f32) {
    let r = Rect::from_center_size(at, egui::Vec2::splat(RADIUS * 2.0 / power));
    let (a, b) = (xf.screen_to_norm(r.min), xf.screen_to_norm(r.max));
    let part = |x: f32| if x.is_finite() { x.clamp(0.0, 1.0) } else { 0.0 };
    (part(a.0.min(b.0)), part(a.1.min(b.1)), part(a.0.max(b.0)), part(a.1.max(b.1)))
}

/// The grid pieces, `side` pixels wide, of a page `w` × `h` pixels large that the lens reaches.
fn pieces_under(xf: &PageXform, at: Pos2, power: f32, (w, h): (u32, u32), side: u32) -> Vec<Tile> {
    let (u0, v0, u1, v1) = shown(xf, at, power);
    let span = |a: f32, b: f32, n: u32| {
        let last = n.saturating_sub(1) / side;
        let cell = |x: f32| ((x * n as f32) as u32 / side).min(last);
        cell(a)..=cell(b)
    };
    let mut out = Vec::new();
    for ty in span(v0, v1, h) {
        for tx in span(u0, u1, w) {
            let (x, y) = (tx * side, ty * side);
            let (tw, th) = (side.min(w.saturating_sub(x)), side.min(h.saturating_sub(y)));
            if tw > 0 && th > 0 {
                out.push(Tile { x, y, w: tw, h: th });
            }
        }
    }
    out
}

/// The part of convex `outline` (points in shares of the page) inside `[u0, v0, u1, v1]`.
fn clip(outline: &[(f32, f32)], [u0, v0, u1, v1]: [f32; 4]) -> Vec<(f32, f32)> {
    // How far inside each edge a point is.
    let inside: [&dyn Fn((f32, f32)) -> f32; 4] = [&|p| p.0 - u0, &|p| u1 - p.0, &|p| p.1 - v0, &|p| v1 - p.1];
    let mut points = outline.to_vec();
    for depth in inside {
        let mut kept = Vec::with_capacity(points.len() + 2);
        for (i, &b) in points.iter().enumerate() {
            let Some(&a) = points.get(if i == 0 { points.len() - 1 } else { i - 1 }) else { continue };
            let (da, db) = (depth(a), depth(b));
            if (da < 0.0) != (db < 0.0) {
                let t = da / (da - db);
                kept.push((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
            }
            if db >= 0.0 {
                kept.push(b);
            }
        }
        points = kept;
    }
    points
}

/// Draw the lens over the pages, inside `area`. `paw` gives it a paw's toes.
pub(crate) fn paint(painter: &Painter, view: &DocView, area: Rect, paper: Color32, t: &Tokens, paw: bool) {
    let Some((page, xf, at)) = view.loupe.at else { return };
    let power = view.loupe.power();
    let painter = painter.with_clip_rect(area);
    let ink = if paw { t.accent_text } else { t.text_muted };
    // A soft edge, so the lens stands clear of the page it lies on.
    for (grow, alpha) in [(9.0, 14), (6.0, 20), (3.0, 30)] {
        painter.circle_filled(at + vec2(0.0, 2.0), RADIUS + grow, Color32::from_black_alpha(alpha));
    }
    if paw {
        for (x, y, rx, ry, lean) in
            [(-0.98, -0.86, 0.23, 0.32, -30.0), (-0.38, -1.30, 0.25, 0.35, -10.0), (0.38, -1.30, 0.25, 0.35, 10.0), (0.98, -0.86, 0.23, 0.32, 30.0)]
        {
            let turn = egui::emath::Rot2::from_angle(f32::to_radians(lean));
            let toe = |grow: f32| -> Vec<Pos2> {
                (0..32)
                    .map(|i| {
                        let (sin, cos) = (i as f32 / 32.0 * std::f32::consts::TAU).sin_cos();
                        at + vec2(x, y) * RADIUS + turn * vec2(cos * (rx * RADIUS + grow), sin * (ry * RADIUS + grow))
                    })
                    .collect()
            };
            painter.add(Shape::convex_polygon(toe(0.0), ink, Stroke::new(2.0, t.card)));
        }
    }
    painter.circle_filled(at, RADIUS, t.pasteboard);
    // The circle, in shares of the page: a point of the lens shows what is `power` times nearer.
    let outline: Vec<(f32, f32)> = (0..72)
        .map(|i| {
            let (sin, cos) = (i as f32 / 72.0 * std::f32::consts::TAU).sin_cos();
            xf.screen_to_norm(at + vec2(cos, sin) * (RADIUS / power))
        })
        .collect();
    let fill = |tex: Option<&TextureHandle>, part: [f32; 4]| {
        let points = clip(&outline, part);
        if points.len() < 3 {
            return;
        }
        let (du, dv) = ((part[2] - part[0]).max(1e-9), (part[3] - part[1]).max(1e-9));
        let mut mesh = tex.map_or_else(egui::Mesh::default, |tex| egui::Mesh::with_texture(tex.id()));
        for (u, v) in &points {
            let uv = if tex.is_some() { pos2((u - part[0]) / du, (v - part[1]) / dv) } else { egui::epaint::WHITE_UV };
            let color = if tex.is_some() { Color32::WHITE } else { paper };
            mesh.vertices.push(egui::epaint::Vertex { pos: at + (xf.norm_to_screen(*u, *v) - at) * power, uv, color });
        }
        for i in 1..points.len() as u32 - 1 {
            mesh.add_triangle(0, i, i + 1);
        }
        painter.add(Shape::mesh(mesh));
    };
    let whole = [0.0, 0.0, 1.0, 1.0];
    fill(None, whole);
    // Stretched until the sharp pieces are in.
    if let Some(p) = view.pages.get(&page) {
        fill(Some(&p.tex), whole);
    }
    if let Some((scale, tag)) = view.loupe.pieces {
        let (w, h) = (device_pixels(xf.pw, scale).max(1) as f32, device_pixels(xf.ph, scale).max(1) as f32);
        for ((_, _, x, y), tex) in view.tiles.iter().filter(|(key, _)| key.0 == page && key.1 == tag) {
            let ([tw, th], x, y) = (tex.size(), *x as f32, *y as f32);
            fill(Some(tex), [x / w, y / h, (x + tw as f32) / w, (y + th as f32) / h]);
        }
    }
    painter.circle_stroke(at, RADIUS, Stroke::new(5.0, ink));
    painter.circle_stroke(at, RADIUS - 3.0, Stroke::new(1.5, t.card));
    let badge = Rect::from_center_size(at + vec2(0.0, RADIUS), vec2(38.0, 20.0));
    painter.rect(badge, 10.0, t.card, Stroke::new(1.5, ink), egui::StrokeKind::Inside);
    painter.text(badge.center(), egui::Align2::CENTER_CENTER, format!("{power}×"), theme::semibold(12.0), t.text);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(rot: u16) -> PageXform {
        let (w, h) = if rot.is_multiple_of(180) { (600.0, 800.0) } else { (800.0, 600.0) };
        PageXform { rect: Rect::from_min_size(pos2(50.0, 20.0), vec2(w, h)), rot, pw: 600.0, ph: 800.0 }
    }

    #[test]
    fn the_lens_asks_only_for_the_pieces_it_shows() {
        let middle = pieces_under(&page(0), pos2(350.0, 532.0), 2.0, (1200, 1600), 1024);
        assert_eq!(middle, [Tile { x: 0, y: 0, w: 1024, h: 1024 }, Tile { x: 0, y: 1024, w: 1024, h: 576 }], "over the seam, both");
        let corner = pieces_under(&page(0), pos2(51.0, 21.0), 4.0, (2400, 3200), 1024);
        assert_eq!(corner, [Tile { x: 0, y: 0, w: 1024, h: 1024 }]);
        // The last pieces end with the page, on every rotation, and damaged sizes ask for nothing odd.
        for rot in [0, 90, 180, 270] {
            let xf = page(rot);
            for at in [xf.rect.min, xf.rect.max, xf.rect.center()] {
                for t in pieces_under(&xf, at, 3.0, (1800, 2400), 1024) {
                    assert!(t.x + t.w <= 1800 && t.y + t.h <= 2400, "{t:?}");
                }
            }
        }
        assert!(pieces_under(&page(0), pos2(f32::NAN, 0.0), 2.0, (0, 0), 64).is_empty());
    }

    #[test]
    fn the_lens_is_cut_at_the_edges_of_a_piece() {
        let square = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];
        let half = clip(&square, [0.5, 0.0, 2.0, 2.0]);
        assert_eq!(half.len(), 4);
        assert!(half.iter().all(|p| p.0 >= 0.5 && p.0 <= 1.0));
        assert!(clip(&square, [3.0, 3.0, 4.0, 4.0]).is_empty());
        assert!(clip(&[], [0.0, 0.0, 1.0, 1.0]).is_empty());
    }
}
