//! Prepare a form (Acrobat's Prepare Form, execution plan M6.6): add fields with the field
//! tools (click for the default size, or drag a rectangle), select, move and resize them, see
//! their name tags, delete them, and edit them in Field Properties.
//!
//! While the Prepare a form panel is open the page shows every field with a light-blue fill and
//! its name; clicks select fields instead of filling them in, as in Acrobat.

use crate::widgets::Tip as _;
use egui::{Color32, CornerRadius, Pos2, Rect, Stroke, vec2};
use pdfcraft_engine::form_scripts::{CalcOp, Calculate, DATE_PRESETS, Format, TIME_PRESETS, Validate, format_value};
use pdfcraft_engine::{BorderStyle, Document, Edit, FieldLook, FieldProps, FormField, FormFieldKind, NewField};
use pdfcraft_render::DocInfo;

use crate::canvas::{DocView, PageToolContext, PageXform};
use crate::comments;
use crate::page_cursor::Layer;
use crate::page_keys::PageKeys;
use crate::page_router::{Hit, Owner, PagePress};
use crate::theme;
use crate::widgets;

mod draft;
mod properties;
mod tabs;

pub use draft::{ACTION_KINDS, ActionDraft, FieldDraft, FieldTab};
pub(crate) use draft::{da_font, da_size};
pub(crate) use properties::{body, enter_confirms, keys_free};

const SELECT_BLUE: Color32 = Color32::from_rgb(0x14, 0x73, 0xE6);
/// Acrobat's field fill in Prepare Form (light blue).
pub(crate) const FIELD_FILL: Color32 = Color32::from_rgba_premultiplied(0x1B, 0x34, 0x54, 0x59);

/// The Add form components tools.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FieldTool {
    Text,
    /// Rows and columns of text fields in the area drawn, set up in a window first.
    TextTable,
    CheckBox,
    Radio,
    Combo,
    List,
    Button,
    Image,
    Date,
    Signature,
}

pub const FIELD_TOOLS: [FieldTool; 10] = [
    FieldTool::Text,
    FieldTool::TextTable,
    FieldTool::CheckBox,
    FieldTool::Radio,
    FieldTool::Combo,
    FieldTool::List,
    FieldTool::Button,
    FieldTool::Image,
    FieldTool::Date,
    FieldTool::Signature,
];

impl FieldTool {
    pub fn command(self) -> &'static str {
        match self {
            FieldTool::Text => "form.add.text",
            FieldTool::TextTable => "form.add.text_table",
            FieldTool::CheckBox => "form.add.checkbox",
            FieldTool::Radio => "form.add.radio",
            FieldTool::Combo => "form.add.combo",
            FieldTool::List => "form.add.list",
            FieldTool::Button => "form.add.button",
            FieldTool::Image => "form.add.image",
            FieldTool::Date => "form.add.date",
            FieldTool::Signature => "form.add.signature",
        }
    }

    pub fn from_command(id: &str) -> Option<Self> {
        FIELD_TOOLS.into_iter().find(|t| t.command() == id)
    }

    pub fn label(self) -> &'static str {
        match self {
            FieldTool::Text => "Text field",
            FieldTool::TextTable => "Text field table",
            FieldTool::CheckBox => "Checkbox",
            FieldTool::Radio => "Radio button",
            FieldTool::Combo => "Drop-down list",
            FieldTool::List => "List box",
            FieldTool::Button => "Button",
            FieldTool::Image => "Image field",
            FieldTool::Date => "Date field",
            FieldTool::Signature => "Digital signature",
        }
    }

    /// The field a click or drag creates. Radio buttons dropped next to a selected radio group
    /// join it with the next free choice.
    pub fn new_field(self, join: Option<&FormField>) -> NewField {
        match self {
            // A table's cells are text fields.
            FieldTool::Text | FieldTool::TextTable => NewField::Text { multiline: false },
            FieldTool::CheckBox => NewField::CheckBox,
            FieldTool::Radio => match join.filter(|f| f.kind == FormFieldKind::Radio) {
                Some(g) => {
                    let taken: Vec<&str> = g.widgets.iter().filter_map(|w| w.on_state.as_deref()).collect();
                    let export =
                        (1..=u64::MAX).map(|i| format!("Choice{i}")).find(|c| !taken.contains(&c.as_str())).unwrap_or_else(|| "Choice".into());
                    NewField::Radio { group: Some(g.name.clone()), export }
                }
                None => NewField::Radio { group: None, export: "Choice1".into() },
            },
            FieldTool::Combo => NewField::Combo { options: Vec::new(), editable: false },
            FieldTool::List => NewField::List { options: Vec::new(), multi: false },
            FieldTool::Button => NewField::Button { caption: String::new() },
            FieldTool::Image => NewField::Image,
            FieldTool::Date => NewField::Date,
            FieldTool::Signature => NewField::Signature,
        }
    }

    /// Width and height in points of a field placed with a single click.
    pub fn default_size(self) -> (f64, f64) {
        match self {
            FieldTool::TextTable => (180.0, 110.0),
            FieldTool::CheckBox | FieldTool::Radio => (14.0, 14.0),
            FieldTool::List => (144.0, 54.0),
            FieldTool::Button => (72.0, 22.0),
            FieldTool::Image => (144.0, 108.0),
            FieldTool::Signature => (180.0, 36.0),
            FieldTool::Date => (108.0, 22.0),
            FieldTool::Text | FieldTool::Combo => (144.0, 22.0),
        }
    }
}

/// What the pointer is doing to a field.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Grab {
    /// Drawing a new field from this screen point.
    Draw(Pos2),
    /// Selecting fields inside a dragged rectangle.
    Select(Pos2),
    /// Moving the selected field; with Shift held, the axis the move keeps to once [`lock_axis`] chose it.
    Move(Option<Axis>),
    /// Resizing by a corner: (moves left edge, moves top edge) in screen terms.
    Corner(bool, bool),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PrepareView {
    /// Show each fillable widget's position in the same order used by Tab and Shift+Tab.
    pub show_tab_numbers: bool,
    /// The selected field and which of its widgets (the anchor of Align and Match Size).
    pub selected: Option<(String, usize)>,
    /// More fields selected with Shift- or ⌘-click.
    pub also: Vec<(String, usize)>,
    /// Select the field an Add field edit creates (the form's length before it).
    pub select_added: Option<usize>,
    grab: Option<(usize, Grab, Pos2)>,
    marquee_before: Option<Vec<(String, usize)>>,
    /// Thai edition: the fields ⌘C copied (field, widget), which ⌘V pastes as new fields.
    pub clipboard: Vec<(String, usize)>,
    /// The text the copy put on the system clipboard (the fields' names): a paste that brings it
    /// back pastes the fields, one that brings anything else was copied since.
    clipboard_mark: Option<String>,
    /// How many times the copied fields have been pasted: each paste lands a step further on.
    pastes: u32,
    /// The page (0-based) those pastes went onto: a paste on another page starts its steps again.
    pasted_on: Option<usize>,
    /// Thai edition: where the pages' pointer (`PagePointer::pos`) was this frame, so ⌘V, read
    /// with the keys, pastes on the page under it.
    pub(crate) pointer: Option<Pos2>,
    /// The form's names before a paste or a ⌘-drag copy: the fields after it that aren't among
    /// them are the copies, selected once the form is read again.
    select_new: Option<Vec<String>>,
    /// Thai edition: the look and font size (0 = auto) last given a text, date, drop-down or list
    /// field in Field Properties, which the next such field drawn takes.
    pub defaults: Option<(FieldLook, f64)>,
    /// Escape ends egui's drag too; ignore its release until the mouse is up.
    ignore_release: bool,
    /// Thai edition: the format painter, holding the look a click on a field gives it.
    pub painter: Option<FieldPainter>,
}

/// The format painter of Prepare a form (Thai edition), as Word's: a field's look taken, given to
/// the next field clicked (with `keep`, to every field clicked until Esc).
#[derive(Clone, Debug, PartialEq)]
pub struct FieldPainter {
    /// The field it was taken from.
    pub from: String,
    /// Its border, fill, line, text colour and font.
    pub look: FieldLook,
    /// Its font size (0: auto) and alignment, for fields that show text.
    pub size: f64,
    pub quadding: i64,
    pub keep: bool,
}

impl FieldPainter {
    /// The edit that gives `field` this look: its appearance, and the text's size and alignment
    /// where it shows text. `None` for the field it was taken from.
    pub(crate) fn edit_for(&self, field: &FormField) -> Option<Edit> {
        if field.name == self.from {
            return None;
        }
        let text = takes_defaults(field.kind);
        let props =
            FieldProps { look: Some(self.look), font_size: text.then_some(self.size), quadding: text.then_some(self.quadding), ..Default::default() };
        Some(Edit::SetFieldProps { name: field.name.clone(), props: Box::new(props) })
    }
}

impl PrepareView {
    /// Cancel a preparation marquee without injecting the terminal pointer release that Escape does.
    pub(crate) fn cancel_pointer_gesture(&mut self) {
        cancel_marquee(self);
        // Unlike Escape, control cancellation never injects a terminal pointer release.
        self.ignore_release = false;
    }

    /// Unique field names: selecting several widgets of one radio group still edits one field.
    pub fn names(&self) -> Vec<String> {
        let mut names = Vec::new();
        for (name, _) in self.selected.iter().chain(self.also.iter()) {
            if !names.contains(name) {
                names.push(name.clone());
            }
        }
        names
    }

    pub(crate) fn select(&mut self, key: (String, usize), extend: bool) {
        if !extend || self.selected.is_none() {
            self.selected = Some(key);
            self.also.clear();
        } else if self.selected.as_ref() == Some(&key) {
            self.selected = if self.also.is_empty() { None } else { Some(self.also.remove(0)) };
        } else if let Some(index) = self.also.iter().position(|k| *k == key) {
            self.also.remove(index);
        } else {
            self.also.push(key);
        }
    }
}

impl PrepareView {
    /// Thai edition: a drag starting on `key` moves it with the fields selected with it when it is
    /// one of them, as its anchor; a drag starting on a field not selected moves it alone.
    fn grab_for_move(&mut self, key: (String, usize)) {
        if self.selected.as_ref() == Some(&key) {
            return;
        }
        if let Some(index) = self.also.iter().position(|k| *k == key) {
            self.also.remove(index);
            if let Some(old) = self.selected.replace(key) {
                self.also.insert(0, old);
            }
        } else {
            self.selected = Some(key);
            self.also.clear();
        }
    }

    /// Thai edition: the selected widgets on `page` that a move of the anchor takes along, the
    /// anchor first, with their rects in user space.
    fn moving_on(&self, form: &[FormField], page: usize) -> Vec<(String, usize, [f64; 4])> {
        self.selected
            .iter()
            .chain(self.also.iter())
            .filter_map(|(name, wi)| {
                let w = form.iter().find(|f| &f.name == name)?.widgets.get(*wi)?;
                (w.page == Some(page)).then(|| (name.clone(), *wi, w.rect))
            })
            .collect()
    }
}

/// Thai edition: how far, on screen, fields at `rects` moved together by `delta` go, kept on the
/// page at `onto` as one group, so they keep their places to each other.
fn group_moved(rects: &[Rect], grab: Grab, delta: egui::Vec2, shift: bool, onto: Rect) -> egui::Vec2 {
    let Some(all) = rects.iter().copied().reduce(|a, b| a.union(b)) else { return egui::Vec2::ZERO };
    kept_on_page(dragged(all, grab, delta, shift), onto, grab).min - all.min
}

fn screen_rect(xf: &PageXform, info: &DocInfo, page: usize, r: [f64; 4]) -> Rect {
    xf.user_rect(info, page, [r[0] as f32, r[1] as f32, r[2] as f32, r[3] as f32])
}

fn to_user(xf: &PageXform, info: &DocInfo, page: usize, p: Pos2) -> [f64; 2] {
    let (vx, vy) = xf.screen_to_view(p);
    let u = info.pages[page].view_to_user(vx, vy);
    [u[0] as f64, u[1] as f64]
}

/// Where a table goes, in view space, for a screen rect drawn with the table tool: a click (a rect
/// under 4 pixels either way) puts the default size's top-left corner at the pointer, moved in from
/// the page's edges as far as it takes to stay on the page.
fn table_rect(xf: &PageXform, r: Rect) -> [f64; 4] {
    let (x0, y0) = xf.screen_to_view(r.min);
    if r.width() < 4.0 || r.height() < 4.0 {
        let (pw, ph) = (f64::from(xf.pw), f64::from(xf.ph));
        let (dw, dh) = FieldTool::TextTable.default_size();
        // Smaller than the default only on a page smaller than it.
        let (w, h) = (dw.min(pw), dh.min(ph));
        let (x, y) = (f64::from(x0).min(pw - w).max(0.0), f64::from(y0).min(ph - h).max(0.0));
        return [x, y, x + w, y + h];
    }
    let (x1, y1) = xf.screen_to_view(r.max);
    [x0, y0, x1, y1].map(f64::from)
}

/// A screen rect → a normalised user-space rect.
fn user_rect(xf: &PageXform, info: &DocInfo, page: usize, r: Rect) -> [f64; 4] {
    let (a, b) = (to_user(xf, info, page, r.min), to_user(xf, info, page, r.max));
    [a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1])]
}

fn handles(r: Rect) -> [(Pos2, bool, bool); 4] {
    [(r.left_top(), true, true), (r.right_top(), false, true), (r.left_bottom(), true, false), (r.right_bottom(), false, false)]
}

/// The direction a Shift-constrained move keeps to.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Axis {
    Horizontal,
    Vertical,
}

impl Axis {
    /// The axis `delta` has gone further along; horizontal on a tie.
    fn of(delta: egui::Vec2) -> Self {
        if delta.x.abs() >= delta.y.abs() { Axis::Horizontal } else { Axis::Vertical }
    }
}

/// How far, in screen pixels, a Shift-move goes before its axis is chosen, so the first pixel of
/// hand jitter does not pick it.
const AXIS_LOCK: f32 = 4.0;

/// The axis a move keeps to with `shift` held: chosen once the drag has gone [`AXIS_LOCK`] pixels,
/// from the direction it has gone furthest, and then kept while Shift stays down, so a drag that
/// turns and crosses the diagonal does not flip it and make the field jump. Releasing Shift frees
/// the move, and pressing it again chooses afresh.
fn lock_axis(axis: Option<Axis>, delta: egui::Vec2, shift: bool) -> Option<Axis> {
    if !shift {
        return None;
    }
    axis.or_else(|| (delta.length() >= AXIS_LOCK).then(|| Axis::of(delta)))
}

/// The rect while a move or resize is in progress. With `shift` held a move keeps to one axis,
/// horizontal or vertical, as Acrobat's Prepare Form does ("To constrain the vertical or horizontal
/// movement as you drag, press and hold Shift"): the one [`lock_axis`] chose, or until it has
/// chosen, the one the drag has gone furthest along. A corner keeps the field's proportions, as it
/// does for comments and stamps.
fn dragged(r: Rect, grab: Grab, delta: egui::Vec2, shift: bool) -> Rect {
    match grab {
        Grab::Move(axis) if shift => r.translate(match axis.unwrap_or_else(|| Axis::of(delta)) {
            Axis::Horizontal => vec2(delta.x, 0.0),
            Axis::Vertical => vec2(0.0, delta.y),
        }),
        Grab::Move(_) => r.translate(delta),
        Grab::Corner(left, top) => {
            let handle = (if left { -1 } else { 1 }, if top { -1 } else { 1 });
            comments::resized(r, handle, delta, comments::corner_ratio(r, None, shift))
        }
        Grab::Draw(_) | Grab::Select(_) => r,
    }
}

/// A field moved or stretched past its page's edge, `page`, brought back onto it (Thai edition): a
/// widget belongs to one page, so one dropped beyond the edge stays that page's, drawn over the
/// next page, where no click reaches it. A move slides the whole field back in (a field bigger
/// than the page keeps its top-left corner on it); a stretch stops at the edge. A rect that does not
/// touch the page at all after a stretch slides back in like a move.
fn kept_on_page(r: Rect, page: Rect, grab: Grab) -> Rect {
    if matches!(grab, Grab::Corner(..)) {
        let kept = r.intersect(page);
        if kept.width() > 0.0 && kept.height() > 0.0 {
            return kept;
        }
    }
    let dx = if r.min.x < page.min.x || r.width() > page.width() { page.min.x - r.min.x } else { (page.max.x - r.max.x).min(0.0) };
    let dy = if r.min.y < page.min.y || r.height() > page.height() { page.min.y - r.min.y } else { (page.max.y - r.max.y).min(0.0) };
    r.translate(vec2(dx, dy))
}

fn tab_badge_rect(widget: Rect, page: Rect, size: egui::Vec2) -> Option<Rect> {
    if !page.is_positive() || !size.is_finite() || size.x < 0.0 || size.y < 0.0 || size.x > page.width() || size.y > page.height() {
        return None;
    }
    let max_x = page.right() - size.x;
    let max_y = page.bottom() - size.y;
    let min = egui::pos2((widget.left() + 3.0).clamp(page.left(), max_x), (widget.top() + 3.0).clamp(page.top(), max_y));
    Some(Rect::from_min_size(min, size))
}

fn place_tab_badge(widget: Rect, page: Rect, size: egui::Vec2, placed: &[Rect]) -> Option<Rect> {
    let preferred = tab_badge_rect(widget, page, size)?;
    if placed.iter().all(|badge| !badge.intersects(preferred)) {
        return Some(preferred);
    }

    let gap = 2.0;
    let step = size + vec2(gap, gap);
    let columns = (((page.width() - size.x) / step.x).floor().max(0.0) as usize).saturating_add(1);
    let rows = (((page.height() - size.y) / step.y).floor().max(0.0) as usize).saturating_add(1);
    let attempts = columns.saturating_mul(rows).min(placed.len().saturating_add(1));
    for slot in 0..attempts {
        let col = slot % columns;
        let row = slot / columns;
        let min = page.min + vec2(col as f32 * step.x, row as f32 * step.y);
        let candidate = Rect::from_min_size(min, size);
        if placed.iter().all(|badge| !badge.intersects(candidate)) {
            return Some(candidate);
        }
    }
    None
}

pub(crate) struct Outcome {
    /// The click or drag belonged to Prepare a form.
    pub consumed: bool,
    /// Open Field Properties for the selected field.
    pub properties: bool,
    /// A field was placed: go back to the Select tool.
    pub placed: bool,
    /// A table of text fields was drawn: open its window for this page and area (view space).
    pub table: Option<(usize, [f64; 4])>,
}

/// What Prepare Form's Select tool has under `p` on `page`: the selected field's corner handles,
/// then a field. A field being moved is placed on the page over the comments; nothing with a field
/// tool, which draws anywhere.
#[allow(clippy::too_many_arguments)]
pub(crate) fn hit(
    xf: &PageXform,
    info: &DocInfo,
    page: usize,
    form: &[FormField],
    tool: Option<FieldTool>,
    allowed: bool,
    prep: &PrepareView,
    p: Pos2,
) -> Option<Hit> {
    if tool.is_some() || !allowed || !xf.rect.contains(p) {
        return None;
    }
    let selected_rect = prep
        .selected
        .as_ref()
        .and_then(|(n, wi)| form.iter().find(|f| &f.name == n)?.widgets.get(*wi).filter(|w| w.page == Some(page)))
        .map(|w| screen_rect(xf, info, page, w.rect));
    if let Some((_, left, top)) = selected_rect.and_then(|r| handles(r).into_iter().find(|(c, ..)| c.distance(p) <= 6.0)) {
        let icon = if left == top { egui::CursorIcon::ResizeNwSe } else { egui::CursorIcon::ResizeNeSw };
        return Some(Hit::new(Owner::PrepareCorner { left, top }, Layer::Handle, icon));
    }
    let (field, widget) = form.iter().enumerate().find_map(|(fi, f)| {
        f.widgets.iter().enumerate().find(|(_, w)| w.page == Some(page) && screen_rect(xf, info, page, w.rect).contains(p)).map(|(wi, _)| (fi, wi))
    })?;
    Some(Hit::new(Owner::PrepareField { field, widget }, Layer::Placed, egui::CursorIcon::Move))
}

/// Pointer input on one page while preparing a form: `press` says whether the press is a field's
/// or a corner's ([`hit`]), nobody's (a field tool draws, the Select tool draws a selection
/// rectangle), or another page's.
pub(crate) fn page_input(
    cx: PageToolContext<'_>,
    form: &[FormField],
    tool: Option<FieldTool>,
    allowed: bool,
    press: PagePress,
    view: &mut DocView,
) -> Outcome {
    let PageToolContext { ui, resp, xf, ptr, page, info, keys, .. } = cx;
    let mut out = Outcome { consumed: false, properties: false, placed: false, table: None };
    let pointer = ptr.pos;
    let prep = &mut view.prepare;

    if prep.marquee_before.is_some() && keys.take(ui.ctx(), egui::Key::Escape) {
        cancel_marquee(prep);
        out.consumed = true;
        return out;
    }
    if prep.ignore_release {
        if !ptr.primary_down {
            prep.ignore_release = false;
        }
        out.consumed = true;
        return out;
    }

    // A grab in progress on this page.
    if let Some((gp, mut grab, start)) = prep.grab
        && gp == page
    {
        out.consumed = true;
        if let (Grab::Move(axis), Some(p)) = (grab, pointer) {
            grab = Grab::Move(lock_axis(axis, p - start, ui.input(|i| i.modifiers.shift)));
            prep.grab = Some((gp, grab, start));
        }
        if resp.drag_stopped() || !ptr.primary_down {
            prep.grab = None;
            let end = pointer.unwrap_or(start);
            match grab {
                Grab::Select(from) => {
                    prep.marquee_before = None;
                    let rect = Rect::from_two_pos(from, end).intersect(xf.rect);
                    for f in form {
                        for (wi, w) in f.widgets.iter().enumerate().filter(|(_, w)| w.page == Some(page)) {
                            if screen_rect(xf, info, page, w.rect).intersects(rect) {
                                let key = (f.name.clone(), wi);
                                if prep.selected.is_none() {
                                    prep.selected = Some(key);
                                } else if prep.selected.as_ref() != Some(&key) && !prep.also.contains(&key) {
                                    prep.also.push(key);
                                }
                            }
                        }
                    }
                }
                Grab::Draw(from) => {
                    let Some(tool) = tool else { return out };
                    if tool == FieldTool::TextTable {
                        out.table = Some((page, table_rect(xf, Rect::from_two_pos(from, end).intersect(xf.rect))));
                        out.placed = true;
                        return out;
                    }
                    let r = Rect::from_two_pos(from, end).intersect(xf.rect);
                    let rect = user_rect(xf, info, page, r);
                    let rect = if r.width() < 4.0 || r.height() < 4.0 {
                        // A click: the default size, top-left at the pointer.
                        let at = to_user(xf, info, page, from);
                        let (w, h) = tool.default_size();
                        [at[0], at[1] - h, at[0] + w, at[1]]
                    } else {
                        rect
                    };
                    let join = prep.selected.as_ref().and_then(|(n, _)| form.iter().find(|f| &f.name == n));
                    prep.select_added = Some(form.len());
                    view.pending_edit = Some(add_field(prep.defaults, page, rect, tool.new_field(join)));
                    out.placed = true;
                }
                Grab::Move(_) => {
                    // Every selected field on the page goes with the one dragged (Thai edition).
                    let group = prep.moving_on(form, page);
                    let delta = end - start;
                    if group.is_empty() || delta.length() < 1.0 {
                        return out;
                    }
                    let shift = ui.input(|i| i.modifiers.shift);
                    let rects: Vec<Rect> = group.iter().map(|(_, _, r)| screen_rect(xf, info, page, *r)).collect();
                    // Let go over another page (Thai edition): the fields go to that page, kept on
                    // it; otherwise they stay on their own.
                    let (to, txf) = view.other_page_at(page, end).filter(|_| !xf.rect.contains(end)).unwrap_or((page, *xf));
                    let by = group_moved(&rects, grab, delta, shift, txf.rect);
                    let moved: Vec<(String, usize, [f64; 4])> =
                        group.into_iter().zip(rects).map(|((name, wi, _), r)| (name, wi, user_rect(&txf, info, to, r.translate(by)))).collect();
                    // ⌘/Ctrl held as they are let go: copies land there, the fields stay (Thai
                    // edition).
                    let copies: Vec<(String, usize, usize, [f64; 4])> = if ui.input(|i| i.modifiers.command) {
                        moved.iter().filter(|(name, ..)| copyable(form, name)).map(|(name, wi, rect)| (name.clone(), *wi, to, *rect)).collect()
                    } else {
                        Vec::new()
                    };
                    if !copies.is_empty() {
                        view.prepare.select_new = Some(form.iter().map(|f| f.name.clone()).collect());
                        view.pending_edit = Some(Edit::CopyFields { copies });
                        return out;
                    }
                    let mut edits: Vec<Edit> = moved
                        .into_iter()
                        .map(|(name, wi, rect)| {
                            if to != page {
                                Edit::MoveFieldToPage { name, widget: wi, page: to, rect }
                            } else {
                                Edit::SetFieldProps { name, props: Box::new(FieldProps { rect: Some((wi, rect)), ..Default::default() }) }
                            }
                        })
                        .collect();
                    view.pending_edit =
                        if edits.len() == 1 { edits.pop() } else { Some(Edit::Batch { label: tl!("Move fields").to_string(), edits }) };
                }
                Grab::Corner(..) => {
                    let Some((name, wi)) = prep.selected.clone() else { return out };
                    let Some(w) = form.iter().find(|f| f.name == name).and_then(|f| f.widgets.get(wi)) else { return out };
                    let delta = end - start;
                    if delta.length() >= 1.0 {
                        let shift = ui.input(|i| i.modifiers.shift);
                        let resized = dragged(screen_rect(xf, info, page, w.rect), grab, delta, shift);
                        let rect = user_rect(xf, info, page, kept_on_page(resized, xf.rect, grab));
                        view.pending_edit =
                            Some(Edit::SetFieldProps { name, props: Box::new(FieldProps { rect: Some((wi, rect)), ..Default::default() }) });
                    }
                }
            }
        }
        return out;
    }

    // The Select tool: what the press is on ([`hit`]), a corner handle or a field; a press nobody
    // holds draws a selection rectangle, or a field with a field tool. A press held by something
    // drawn over the fields (a comment) is not Prepare's, though its drag is once that something
    // lets it go (a highlight's, `PageRouter::drag_began`).
    let free = press == PagePress::Free;
    let held = matches!(press, PagePress::Mine(Owner::PrepareField { .. } | Owner::PrepareCorner { .. }));
    let hit = match press {
        PagePress::Mine(Owner::PrepareField { field, widget }) => form.get(field).map(|f| (f, widget)),
        _ => None,
    };
    // A drag starts from where its press began on this page: egui may see it only once the pointer
    // is past the page's edge.
    if allowed
        && ptr.drag_started
        && (held || free)
        && let Some(origin) = ptr.origin.filter(|o| xf.rect.contains(*o))
    {
        out.consumed = true;
        if tool.is_some() {
            prep.grab = Some((page, Grab::Draw(origin), origin));
        } else if let PagePress::Mine(Owner::PrepareCorner { left, top }) = press {
            prep.grab = Some((page, Grab::Corner(left, top), origin));
        } else if let Some((f, wi)) = hit {
            prep.grab_for_move((f.name.clone(), wi));
            prep.grab = Some((page, Grab::Move(None), origin));
        } else {
            prep.marquee_before = Some(prep.selected.iter().chain(prep.also.iter()).cloned().collect());
            if !ui.input(|i| i.modifiers.shift || i.modifiers.command) {
                prep.selected = None;
                prep.also.clear();
            }
            prep.grab = Some((page, Grab::Select(origin), origin));
        }
        return out;
    }
    let Some(p) = pointer.filter(|p| xf.rect.contains(*p)) else { return out };
    if !allowed {
        return out;
    }
    if let Some(tool) = tool {
        view.cursor.claim(Layer::ToolArea, egui::CursorIcon::Crosshair);
        // A click without a drag places the field at once.
        if free && resp.clicked() {
            out.consumed = true;
            if tool == FieldTool::TextTable {
                out.table = Some((page, table_rect(xf, Rect::from_min_size(p, egui::Vec2::ZERO))));
                out.placed = true;
                return out;
            }
            let at = to_user(xf, info, page, p);
            let (w, h) = tool.default_size();
            let join = prep.selected.as_ref().and_then(|(n, _)| form.iter().find(|f| &f.name == n));
            prep.select_added = Some(form.len());
            view.pending_edit = Some(add_field(prep.defaults, page, [at[0], at[1] - h, at[0] + w, at[1]], tool.new_field(join)));
            out.placed = true;
        }
        return out;
    }
    // The format painter (Thai edition).
    if painter_input(ui, resp, keys, hit.map(|(f, _)| f), view) {
        out.consumed = true;
        return out;
    }
    let prep = &mut view.prepare;
    if resp.double_clicked() && hit.is_some() && !ui.input(|i| i.modifiers.shift || i.modifiers.command) {
        out.consumed = true;
        out.properties = true;
        return out;
    }
    if resp.clicked() && (held || free) {
        let extend = ui.input(|i| i.modifiers.shift || i.modifiers.command);
        match hit {
            // Shift/⌘-click adds or removes a field from the selection.
            Some((f, wi)) => {
                prep.select((f.name.clone(), wi), extend);
                out.consumed = true;
            }
            None if !held => {
                prep.selected = None;
                prep.also.clear();
            }
            None => out.consumed = true,
        }
    }
    out.consumed |= held;
    out
}

/// A right-click on widget `widget` of field `field` (the top hit there, [`hit`]): the field is
/// selected, so the menu acts on it. Part of a selection of several, it becomes the anchor the
/// others line up with. Not while a field is dragged or a rectangle drawn: the release acts on
/// the selection the drag began with.
pub(crate) fn context(form: &[FormField], field: usize, widget: usize, view: &mut DocView) {
    let Some(f) = form.get(field) else { return };
    let key = (f.name.clone(), widget);
    let prep = &mut view.prepare;
    if prep.grab.is_some() || prep.ignore_release {
        return;
    }
    if let Some(i) = prep.also.iter().position(|k| *k == key) {
        prep.also.remove(i);
        if let Some(old) = prep.selected.replace(key) {
            prep.also.push(old);
        }
    } else if prep.selected.as_ref() != Some(&key) {
        prep.selected = Some(key);
        prep.also.clear();
    }
}

/// Align, Center, Distribute and Set Fields to Same Size (Prepare a form, several fields
/// selected).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrange {
    AlignLeft,
    AlignRight,
    AlignTop,
    AlignBottom,
    /// Centres on one vertical line (the anchor's).
    AlignCenterH,
    /// Centres on one horizontal line.
    AlignCenterV,
    DistributeH,
    DistributeV,
    SameWidth,
    SameHeight,
    SameSize,
}

impl Arrange {
    pub fn label(self) -> &'static str {
        match self {
            Arrange::AlignLeft | Arrange::AlignRight | Arrange::AlignTop | Arrange::AlignBottom | Arrange::AlignCenterH | Arrange::AlignCenterV => {
                "Align fields"
            }
            Arrange::DistributeH | Arrange::DistributeV => "Distribute fields",
            Arrange::SameWidth | Arrange::SameHeight | Arrange::SameSize => "Match field sizes",
        }
    }
}

/// The edits that arrange the selected widgets (user space; the anchor stays put).
pub fn arrange(form: &[FormField], anchor: &(String, usize), others: &[(String, usize)], op: Arrange) -> Option<Edit> {
    let rect_of = |k: &(String, usize)| form.iter().find(|f| f.name == k.0).and_then(|f| f.widgets.get(k.1)).map(|w| w.rect);
    let a = rect_of(anchor)?;
    let mut items: Vec<((String, usize), [f64; 4])> = others.iter().filter_map(|k| rect_of(k).map(|r| (k.clone(), r))).collect();
    if items.is_empty() {
        return None;
    }
    let (aw, ah) = (a[2] - a[0], a[3] - a[1]);
    let mut moved: Vec<((String, usize), [f64; 4])> = Vec::new();
    match op {
        Arrange::DistributeH | Arrange::DistributeV => {
            // Even gaps between all selected fields (the outermost stay).
            items.push((anchor.clone(), a));
            if items.len() < 3 {
                return None;
            }
            let horiz = op == Arrange::DistributeH;
            items.sort_by(|x, y| if horiz { x.1[0].total_cmp(&y.1[0]) } else { y.1[3].total_cmp(&x.1[3]) });
            let size = |r: &[f64; 4]| if horiz { r[2] - r[0] } else { r[3] - r[1] };
            let (first, last) = (items[0].1, items[items.len() - 1].1);
            let span = if horiz { last[2] - first[0] } else { first[3] - last[1] };
            let total: f64 = items.iter().map(|(_, r)| size(r)).sum();
            let gap = (span - total) / (items.len() - 1) as f64;
            let mut at = if horiz { first[0] } else { first[3] };
            for (k, r) in &items {
                let s = size(r);
                let nr = if horiz { [at, r[1], at + s, r[3]] } else { [r[0], at - s, r[2], at] };
                at = if horiz { at + s + gap } else { at - s - gap };
                moved.push((k.clone(), nr));
            }
        }
        _ => {
            for (k, r) in items {
                let (w, h) = (r[2] - r[0], r[3] - r[1]);
                let nr = match op {
                    Arrange::AlignLeft => [a[0], r[1], a[0] + w, r[3]],
                    Arrange::AlignRight => [a[2] - w, r[1], a[2], r[3]],
                    Arrange::AlignTop => [r[0], a[3] - h, r[2], a[3]],
                    Arrange::AlignBottom => [r[0], a[1], r[2], a[1] + h],
                    Arrange::AlignCenterH => {
                        let cx = (a[0] + a[2]) / 2.0;
                        [cx - w / 2.0, r[1], cx + w / 2.0, r[3]]
                    }
                    Arrange::AlignCenterV => {
                        let cy = (a[1] + a[3]) / 2.0;
                        [r[0], cy - h / 2.0, r[2], cy + h / 2.0]
                    }
                    Arrange::SameWidth => [r[0], r[1], r[0] + aw, r[3]],
                    Arrange::SameHeight => [r[0], r[3] - ah, r[2], r[3]],
                    _ => [r[0], r[3] - ah, r[0] + aw, r[3]],
                };
                moved.push((k, nr));
            }
        }
    }
    let edits: Vec<Edit> = moved
        .into_iter()
        .filter(|(k, nr)| rect_of(k).is_some_and(|r| r.iter().zip(nr).any(|(x, y)| (x - y).abs() > 1e-6)))
        .map(|((name, wi), rect)| Edit::SetFieldProps { name, props: Box::new(FieldProps { rect: Some((wi, rect)), ..Default::default() }) })
        .collect();
    (!edits.is_empty()).then(|| Edit::Batch { label: op.label().into(), edits })
}

/// Fields with their light-blue fill and name tags, the selection with its handles, and the
/// rectangle being drawn or dragged to the pages' `pointer`.
pub(crate) fn paint_page(cx: PageToolContext<'_>, form: &[FormField], tab_order: &[(usize, usize)], view: &DocView) {
    let PageToolContext { ui, xf, page, info, ptr, .. } = cx;
    let painter = ui.painter();
    let pointer = ptr.pos;
    let prep = &view.prepare;
    let grab = prep.grab.filter(|(gp, ..)| *gp == page);
    let zoom = xf.zoom().clamp(0.5, 3.0);
    let shift = ui.input(|i| i.modifiers.shift);
    // How far the selected fields on this page are being moved, together (Thai edition). Over
    // another page they are kept on that one, where they will land.
    let moving = match (grab, pointer) {
        (Some((_, g @ Grab::Move(_), start)), Some(p)) => {
            let on = if xf.rect.contains(p) { xf.rect } else { view.other_page_at(page, p).map_or(xf.rect, |(_, other)| other.rect) };
            let rects: Vec<Rect> = prep.moving_on(form, page).iter().map(|(_, _, r)| screen_rect(xf, info, page, *r)).collect();
            Some(group_moved(&rects, g, p - start, shift, on))
        }
        _ => None,
    };
    for f in form {
        for (wi, w) in f.widgets.iter().enumerate().filter(|(_, w)| w.page == Some(page)) {
            let mut r = screen_rect(xf, info, page, w.rect);
            let primary = prep.selected.as_ref().is_some_and(|(n, i)| n == &f.name && *i == wi);
            let also = prep.also.iter().any(|(n, i)| n == &f.name && *i == wi);
            let selected = primary || also;
            if selected && let Some(by) = moving {
                r = r.translate(by);
            } else if primary && let (Some((_, g @ Grab::Corner(..), start)), Some(p)) = (grab, pointer) {
                r = kept_on_page(dragged(r, g, p - start, shift), xf.rect, g);
            }
            painter.rect_filled(r, CornerRadius::ZERO, FIELD_FILL);
            painter.rect_stroke(
                r,
                CornerRadius::ZERO,
                Stroke::new(1.0, if selected { SELECT_BLUE } else { Color32::from_gray(90) }),
                egui::StrokeKind::Inside,
            );
            // The name tag: white text on black, clipped to the field.
            // The full name, as Acrobat shows it: MASTER.first, not first (#2696).
            let label = f.name.as_str();
            let font = theme::regular((9.0 * zoom).clamp(7.0, 13.0));
            let galley = painter.layout_no_wrap(label.to_string(), font, Color32::WHITE);
            let size = galley.size() + vec2(6.0, 2.0);
            let tag = Rect::from_center_size(r.center(), size);
            let clip = painter.clip_rect().intersect(r);
            let p2 = painter.with_clip_rect(clip);
            p2.rect_filled(tag, CornerRadius::same(1), if selected { SELECT_BLUE } else { Color32::BLACK });
            p2.galley(tag.min + vec2(3.0, 1.0), galley, Color32::WHITE);
            if selected {
                painter.rect_stroke(r.expand(1.0), CornerRadius::ZERO, Stroke::new(2.0, SELECT_BLUE), egui::StrokeKind::Outside);
            }
            if primary {
                for (c, ..) in handles(r) {
                    painter.circle(c, 3.5, Color32::WHITE, Stroke::new(1.5, SELECT_BLUE));
                }
            }
        }
    }
    if prep.show_tab_numbers {
        let mut placed = Vec::new();
        for (number, (fi, wi)) in tab_order.iter().copied().enumerate() {
            let Some(field) = form.get(fi) else { continue };
            let Some(widget) = field.widgets.get(wi) else { continue };
            if widget.page != Some(page) {
                continue;
            }
            let mut r = screen_rect(xf, info, page, widget.rect);
            let primary = prep.selected.as_ref().is_some_and(|(name, index)| name == &field.name && *index == wi);
            let selected = primary || prep.also.iter().any(|(name, index)| name == &field.name && *index == wi);
            if selected && let Some(by) = moving {
                r = r.translate(by);
            } else if primary && let (Some((_, g @ Grab::Corner(..), start)), Some(pointer)) = (grab, pointer) {
                r = kept_on_page(dragged(r, g, pointer - start, shift), xf.rect, g);
            }
            let label = number.saturating_add(1).to_string();
            let font = theme::semibold((10.0 * zoom).clamp(8.0, 14.0));
            let galley = painter.layout_no_wrap(label, font, Color32::WHITE);
            let Some(badge) = place_tab_badge(r, xf.rect, galley.size() + vec2(8.0, 5.0), &placed) else { continue };
            placed.push(badge);
            let clipped = painter.with_clip_rect(painter.clip_rect().intersect(xf.rect));
            clipped.rect_filled(badge, CornerRadius::same(3), SELECT_BLUE);
            clipped.galley(badge.min + vec2(4.0, 2.0), galley, Color32::WHITE);
        }
    }
    if let (Some((_, Grab::Draw(from) | Grab::Select(from), _)), Some(p)) = (grab, pointer) {
        let r = Rect::from_two_pos(from, p).intersect(xf.rect);
        painter.rect_filled(r, CornerRadius::ZERO, FIELD_FILL);
        painter.rect_stroke(r, CornerRadius::ZERO, Stroke::new(1.0, SELECT_BLUE), egui::StrokeKind::Inside);
    }
}

/// Delete the selected field and every field selected with it (#95), as one undoable step, and
/// clear the selection. Each selection is one widget, so selecting one radio button of a group,
/// or one copy of a duplicated field, deletes only that one, as in Acrobat (#4609); a field's
/// last widget takes the field with it.
pub(crate) fn delete_selected(prep: &mut PrepareView) -> Option<Edit> {
    let first = prep.selected.take()?;
    let mut picked = vec![first];
    for w in std::mem::take(&mut prep.also) {
        if !picked.contains(&w) {
            picked.push(w);
        }
    }
    // A field's later widgets first, so the indices of the ones still to go don't shift.
    picked.sort_by_key(|w| std::cmp::Reverse(w.1));
    if picked.len() == 1 {
        return picked.pop().map(|(name, widget)| Edit::DeleteWidget { name, widget });
    }
    let label = format!("Delete {} fields", picked.len());
    Some(Edit::Batch { label, edits: picked.into_iter().map(|(name, widget)| Edit::DeleteWidget { name, widget }).collect() })
}

/// The arrow keys move the selected field a point, Shift and an arrow ten points, as in Acrobat,
/// as the object nudge does (`object_ui::nudge_keys`) and as dragging it does (#2608). The keys
/// are consumed before the view turns the page with them; one press is one undo step.
pub(crate) fn nudge_keys(ctx: &egui::Context, keys: PageKeys, view: &mut DocView, doc: &Document) {
    if ctx.egui_wants_keyboard_input() || view.prepare.grab.is_some() {
        return;
    }
    let Some((name, wi)) = view.prepare.selected.clone() else { return };
    let Some(w) = doc.form.iter().find(|f| f.name == name).and_then(|f| f.widgets.get(wi)) else { return };
    let Some(page) = w.page else { return };
    let Some(xf) = view.page_xform(page) else { return };
    use egui::Key;
    let mut step = egui::Vec2::ZERO;
    // Only an arrow pressed alone or with Shift, judged by each press's own modifiers (the
    // frame's can differ when a key is let go in the same frame). Alt+← / Alt+→ go back and
    // forward through the view history (#3632) and Alt+↑ / ↓ is Calculation order's move.
    keys.take_presses(ctx, |key, modifiers| {
        if modifiers.alt || modifiers.ctrl || modifiers.command || modifiers.mac_cmd {
            return false;
        }
        let direction = match key {
            Key::ArrowLeft => egui::vec2(-1.0, 0.0),
            Key::ArrowRight => egui::vec2(1.0, 0.0),
            Key::ArrowUp => egui::vec2(0.0, -1.0),
            Key::ArrowDown => egui::vec2(0.0, 1.0),
            _ => return false,
        };
        step += direction * if modifiers.shift { 10.0 } else { 1.0 };
        true
    });
    if step == egui::Vec2::ZERO {
        return;
    }
    // A point in view space whatever the zoom and whatever way the view is turned; the page's own
    // rotation turns it into the user-space move the widget's rect is stored in.
    let c = xf.rect.center();
    let unit = |d: egui::Vec2| {
        let (a, b) = (xf.screen_to_view(c), xf.screen_to_view(c + d));
        let v = egui::vec2(b.0 - a.0, b.1 - a.1);
        if v.length() > 0.0 { v / v.length() } else { egui::Vec2::ZERO }
    };
    let delta = unit(egui::vec2(1.0, 0.0)) * step.x + unit(egui::vec2(0.0, 1.0)) * step.y;
    let Ok(offset) = doc.object_move_offset(page, [f64::from(delta.x), f64::from(delta.y)]) else { return };
    let r = w.rect;
    let rect = [r[0] + offset[0], r[1] + offset[1], r[2] + offset[0], r[3] + offset[1]];
    // Kept on the page; a field already off it (moved there before this was kept) comes back.
    // Only a rect off the page goes through the screen and back, so a nudge on it stays exact.
    let on_screen = screen_rect(&xf, &doc.info, page, rect);
    let kept = kept_on_page(on_screen, xf.rect, Grab::Move(None));
    let rect = if kept == on_screen { rect } else { user_rect(&xf, &doc.info, page, kept) };
    view.pending_edit = Some(Edit::SetFieldProps { name, props: Box::new(FieldProps { rect: Some((wi, rect)), ..Default::default() }) });
}

/// Delete removes the selected fields; Escape clears the selection.
pub(crate) fn select_all(view: &mut DocView, form: &[FormField]) {
    let mut selected =
        form.iter().flat_map(|f| f.widgets.iter().enumerate().filter(|(_, w)| w.page == Some(view.current)).map(|(wi, _)| (f.name.clone(), wi)));
    view.prepare.selected = selected.next();
    view.prepare.also = selected.collect();
}

fn cancel_marquee(prep: &mut PrepareView) {
    prep.grab = None;
    prep.ignore_release = true;
    if let Some(before) = prep.marquee_before.take() {
        let mut before = before.into_iter();
        prep.selected = before.next();
        prep.also = before.collect();
    }
}

/// Adding `kind` on `page` at `rect`: a text, date, drop-down or list field takes `defaults`, the
/// look last given one (Thai edition), in the same undo step.
fn add_field(defaults: Option<(FieldLook, f64)>, page: usize, rect: [f64; 4], kind: NewField) -> Edit {
    match defaults {
        Some((look, size)) if matches!(kind, NewField::Text { .. } | NewField::Date | NewField::Combo { .. } | NewField::List { .. }) => {
            Edit::AddFieldWith { page, rect, kind, props: Box::new(FieldProps { look: Some(look), font_size: Some(size), ..Default::default() }) }
        }
        _ => Edit::AddField { page, rect, kind, name: None },
    }
}

/// The format painter over a page (Thai edition): a click on a field (`hit`) gives it the look
/// taken; Esc puts the painter down. Over a field, the pointer says it will paint. `true` when it
/// took the input.
fn painter_input(ui: &egui::Ui, resp: &egui::Response, keys: PageKeys, hit: Option<&FormField>, view: &mut DocView) -> bool {
    let Some(painter) = view.prepare.painter.clone() else { return false };
    if keys.take(ui.ctx(), egui::Key::Escape) {
        view.prepare.painter = None;
        return true;
    }
    let Some(field) = hit else { return false };
    view.cursor.claim(Layer::Drag, egui::CursorIcon::Copy);
    if !resp.clicked() {
        return false;
    }
    if let Some(edit) = painter.edit_for(field)
        && view.pending_edit.is_none()
    {
        view.pending_edit = Some(edit);
    }
    if !painter.keep {
        view.prepare.painter = None;
    }
    true
}

/// Thai edition: the format painter's button, for the field selected first: a click takes its look
/// for the next field clicked, a double click for every field clicked until Esc; a click while it
/// is on puts it down.
fn painter_button(app: &mut crate::PdfCraftApp, ui: &mut egui::Ui) {
    let Some((i, id)) = app.active_ids() else { return };
    let Some(doc) = app.session.get(id) else { return };
    let Some(view) = app.views.get(i) else { return };
    let on = view.prepare.painter.is_some();
    let source = view.prepare.selected.as_ref().and_then(|(n, _)| doc.form.iter().find(|f| &f.name == n));
    if source.is_none() && !on {
        return;
    }
    let taken = source.and_then(|f| Some((f.name.clone(), doc.field_look(&f.name)?, draft::da_size(&f.da), f.quadding)));
    let can = doc.allows_modification();
    let resp = ui
        .add_enabled_ui(can, |ui| ui.horizontal(|ui| crate::widgets::icon_pill(ui, "brush", tl!("Format painter"), on)).inner)
        .inner
        .tip(tl!("Click, then click a field to give it this field's look: font, size, colours, border and alignment. Double-click to format several fields; Esc stops."));
    let keep = resp.double_clicked();
    if let Some(view) = app.views.get_mut(i)
        && (resp.clicked() || keep)
    {
        view.prepare.painter = match taken {
            Some((from, look, size, quadding)) if !on || keep => Some(FieldPainter { from, look, size, quadding, keep }),
            _ => None,
        };
    }
    ui.add_space(4.0);
}

/// Thai edition: whether a field of `kind` takes the look last given one when it is drawn.
pub(crate) fn takes_defaults(kind: FormFieldKind) -> bool {
    matches!(kind, FormFieldKind::Text | FormFieldKind::Combo | FormFieldKind::List)
}

/// Thai edition: Prepare a form's Format text, for the selected text, drop-down and list fields:
/// a change applies to each of them in one undo step, and becomes the look new fields take.
pub(crate) fn format_selected(app: &mut crate::PdfCraftApp, ui: &mut egui::Ui, t: &theme::Tokens) {
    painter_button(app, ui);
    let Some((i, id)) = app.active_ids() else { return };
    let Some(doc) = app.session.get(id) else { return };
    let Some(view) = app.views.get(i) else { return };
    let names: Vec<String> = view.prepare.names().into_iter().filter(|n| doc.form.iter().any(|f| &f.name == n && takes_defaults(f.kind))).collect();
    let Some(first) = names.first().and_then(|n| doc.form.iter().find(|f| &f.name == n)) else { return };
    let Some(look) = doc.field_look(&first.name) else { return };
    let size = draft::da_size(&first.da);
    let can = doc.allows_modification();
    let quadding = first.quadding;
    let changed = ui.add_enabled_ui(can, |ui| crate::format_text_ui::field_format(ui, t, &look, size, quadding)).inner;
    ui.add_space(6.0);
    if changed == crate::format_text_ui::FieldFormat::default() {
        return;
    }
    let patch =
        pdfcraft_engine::FieldLookPatch { font: changed.font, bold: changed.bold, italic: changed.italic, text: changed.color, ..Default::default() };
    let edits: Vec<Edit> = names
        .iter()
        .map(|name| Edit::SetFieldProps {
            name: name.clone(),
            props: Box::new(FieldProps {
                appearance: (patch != pdfcraft_engine::FieldLookPatch::default()).then_some(patch),
                font_size: changed.size,
                quadding: changed.align,
                ..Default::default()
            }),
        })
        .collect();
    let edit = match <[Edit; 1]>::try_from(edits) {
        Ok([one]) => one,
        Err(edits) => Edit::Batch { label: "Change field properties".into(), edits },
    };
    if app.apply_edit(edit)
        && let Some(doc) = app.session.get(id)
        && let Some(look) = doc.field_look(&names[0])
        && let Some(f) = doc.form.iter().find(|f| f.name == names[0])
        && let Some(view) = app.views.get_mut(i)
    {
        view.prepare.defaults = Some((look, draft::da_size(&f.da)));
    }
}

/// Thai edition: whether field `name` can be copied as a field of its own (not a radio button,
/// which belongs to its group, nor a signature field).
fn copyable(form: &[FormField], name: &str) -> bool {
    form.iter().find(|f| f.name == name).is_some_and(|f| !matches!(f.kind, FormFieldKind::Radio | FormFieldKind::Signature))
}

/// Thai edition: copy the selected fields (Copy in the field's menu, ⌘C). Their names go on the
/// system clipboard too: Windows sends ⌘V as a paste of the clipboard's text, and only when it has
/// some.
pub(crate) fn copy_selected(ctx: &egui::Context, prep: &mut PrepareView, form: &[FormField]) -> bool {
    let picked: Vec<(String, usize)> = prep.selected.iter().chain(prep.also.iter()).filter(|(n, _)| copyable(form, n)).cloned().collect();
    if picked.is_empty() {
        return false;
    }
    let mark = picked.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>().join(", ");
    ctx.copy_text(mark.clone());
    prep.clipboard_mark = Some(mark);
    prep.clipboard = picked;
    prep.pastes = 0;
    prep.pasted_on = None;
    true
}

/// How far each paste lands from the copied fields, in points, right and down.
const PASTE_STEP: f64 = 12.0;

/// Thai edition: where the copied fields `clipboard` land when pasted on `page` (0-based) after
/// `pastes` earlier pastes there: on that page, at their own place, a step further right and down
/// for each paste; a copy on its own page starts one step on, so it never covers its field.
fn paste_targets(clipboard: &[(String, usize)], form: &[FormField], pastes: u32, page: usize) -> Vec<(String, usize, usize, [f64; 4])> {
    clipboard
        .iter()
        .filter_map(|(name, wi)| {
            let w = form.iter().find(|f| &f.name == name)?.widgets.get(*wi)?;
            let own = w.page? == page;
            let step = PASTE_STEP * f64::from(if own { pastes.saturating_add(1) } else { pastes });
            let r = w.rect;
            Some((name.clone(), *wi, page, [r[0] + step, r[1] - step, r[2] + step, r[3] - step]))
        })
        .collect()
}

/// Thai edition: paste the copied fields onto `page` with their top-left corner at `at` (user
/// space), where the page was right-clicked (Paste fields in the page's menu, so a page with no
/// field to right-click can take them), kept on the page. The copies are selected.
pub(crate) fn paste_copied_at(view: &mut DocView, form: &[FormField], info: &DocInfo, page: usize, at: [f64; 2]) -> bool {
    let xf = view.page_xform(page);
    let prep = &mut view.prepare;
    let mut copies = paste_targets(&prep.clipboard, form, 0, usize::MAX);
    if copies.is_empty() {
        return false;
    }
    let (left, top) = copies.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(l, t), c| (l.min(c.3[0]), t.max(c.3[3])));
    let (dx, dy) = (at[0] - left, at[1] - top);
    for c in &mut copies {
        c.2 = page;
        c.3 = [c.3[0] + dx, c.3[1] + dy, c.3[2] + dx, c.3[3] + dy];
    }
    if let Some(xf) = xf {
        let rects: Vec<Rect> = copies.iter().map(|c| screen_rect(&xf, info, page, c.3)).collect();
        if let Some(all) = rects.iter().copied().reduce(|a, b| a.union(b)) {
            let shift = kept_on_page(all, xf.rect, Grab::Move(None)).min - all.min;
            if shift != egui::Vec2::ZERO {
                for (c, r) in copies.iter_mut().zip(rects) {
                    c.3 = user_rect(&xf, info, page, r.translate(shift));
                }
            }
        }
    }
    prep.pastes = 0;
    prep.pasted_on = None;
    prep.select_new = Some(form.iter().map(|f| f.name.clone()).collect());
    view.pending_edit = Some(Edit::CopyFields { copies });
    true
}

/// How far, on screen, pasted fields at `rects` move to be seen: nothing when any of them shows in
/// `visible` (the part of their page on screen), otherwise as far as puts them, together, in the
/// middle of it, kept on the page, `page`.
fn into_view(rects: &[Rect], visible: Rect, page: Rect) -> egui::Vec2 {
    let Some(all) = rects.iter().copied().reduce(|a, b| a.union(b)) else { return egui::Vec2::ZERO };
    if !visible.is_positive() || rects.iter().any(|r| r.intersects(visible)) {
        return egui::Vec2::ZERO;
    }
    let centred = all.translate(visible.center() - all.center());
    kept_on_page(centred, page, Grab::Move(None)).min - all.min
}

/// Thai edition: paste the copied fields as new fields (Paste in the menu, ⌘V) on `page`, each a
/// step further right and down than the last paste there; the copies are selected. Fields copied
/// on one page paste onto another at the same place.
pub(crate) fn paste_copied(view: &mut DocView, form: &[FormField], info: &DocInfo, page: usize) -> bool {
    let (xf, viewport) = (view.page_xform(page), view.viewport_screen);
    let prep = &mut view.prepare;
    if prep.pasted_on != Some(page) {
        prep.pastes = 0;
    }
    let mut copies = paste_targets(&prep.clipboard, form, prep.pastes, page);
    if copies.is_empty() {
        return false;
    }
    // Copies whose place is off screen (a field from the foot of one page pasted while the top of
    // the next shows) come to the middle of the page's part in view (Thai edition).
    if let Some(xf) = xf
        && viewport.is_positive()
    {
        let rects: Vec<Rect> = copies.iter().map(|c| screen_rect(&xf, info, page, c.3)).collect();
        let shift = into_view(&rects, xf.rect.intersect(viewport), xf.rect);
        if shift != egui::Vec2::ZERO {
            for (c, r) in copies.iter_mut().zip(rects) {
                c.3 = user_rect(&xf, info, page, r.translate(shift));
            }
        }
    }
    prep.pastes = prep.pastes.saturating_add(1);
    prep.pasted_on = Some(page);
    prep.select_new = Some(form.iter().map(|f| f.name.clone()).collect());
    view.pending_edit = Some(Edit::CopyFields { copies });
    true
}

/// Thai edition: ⌘C copies the selected fields and ⌘V pastes them, while no text field has focus
/// and nothing is over the pages.
pub(crate) fn clipboard_keys(ctx: &egui::Context, keys: PageKeys, view: &mut DocView, form: &[FormField], info: &DocInfo) {
    if ctx.egui_wants_keyboard_input() {
        return;
    }
    let copy_event = keys.clipboard(ctx).copy;
    // A paste of the names the copy left on the clipboard: anything else was copied since.
    let pasted = keys.pasted_text(ctx);
    let (mut copy, mut paste) = (copy_event, pasted.is_some() && pasted == view.prepare.clipboard_mark);
    keys.take_presses(ctx, |key, m| match key {
        egui::Key::C if m.command && !m.shift && !m.alt => {
            copy = true;
            true
        }
        egui::Key::V if m.command && !m.shift && !m.alt => {
            paste = true;
            true
        }
        _ => false,
    });
    if copy {
        copy_selected(ctx, &mut view.prepare, form);
    } else if paste {
        // The page under the pointer, or else the page in view. The current page alone isn't
        // enough: clicking a field to copy it makes its page current, and a page wholly on screen
        // stays current, so with two pages showing the copies went back to the first one.
        let page =
            view.prepare.pointer.and_then(|p| view.page_xforms().into_iter().find(|(_, xf)| xf.rect.contains(p))).map_or(view.current, |(i, _)| i);
        paste_copied(view, form, info, page);
    }
}

/// Delete removes the selected fields and Escape deselects them, while no text field has focus and
/// nothing is over the pages.
pub(crate) fn keys(ctx: &egui::Context, keys: PageKeys, view: &mut DocView) {
    if ctx.egui_wants_keyboard_input() {
        return;
    }
    if view.prepare.marquee_before.is_some() && keys.take(ctx, egui::Key::Escape) {
        cancel_marquee(&mut view.prepare);
        return;
    }
    if view.prepare.selected.is_none() {
        return;
    }
    let del = keys.pressed(ctx, egui::Key::Delete) || keys.pressed(ctx, egui::Key::Backspace);
    if del {
        view.pending_edit = delete_selected(&mut view.prepare);
    } else if keys.pressed(ctx, egui::Key::Escape) {
        view.prepare.selected = None;
        view.prepare.also.clear();
    }
}

/// After an Add field edit: select the new field (the form's last).
pub(crate) fn after_refresh(view: &mut DocView, form: &[FormField]) {
    view.prepare.also.retain(|(name, wi)| form.iter().any(|f| &f.name == name && *wi < f.widgets.len()));
    // Copies pasted or dragged (Thai edition): the fields that weren't there before are selected.
    if let Some(before) = view.prepare.select_new.take() {
        let mut new = form.iter().filter(|f| !before.contains(&f.name)).map(|f| (f.name.clone(), 0));
        if let Some(first) = new.next() {
            view.prepare.selected = Some(first);
            view.prepare.also = new.collect();
        }
    }
    if let Some(n) = view.prepare.select_added.take() {
        if form.len() > n
            && let Some(f) = form.last()
        {
            view.prepare.selected = Some((f.name.clone(), 0));
        } else if let Some((name, _)) = &view.prepare.selected
            && let Some(f) = form.iter().find(|f| &f.name == name)
        {
            // A radio button joined the selected group: select the new button.
            view.prepare.selected = Some((f.name.clone(), f.widgets.len().saturating_sub(1)));
        }
    }
    if let Some((name, wi)) = &view.prepare.selected
        && !form.iter().any(|f| &f.name == name && *wi < f.widgets.len())
    {
        view.prepare.selected = None;
    }
}

#[cfg(test)]
mod tests {
    use egui::pos2;

    use super::*;

    /// A text field `name` with one widget on `page` at `rect`.
    fn text_field(name: &str, page: usize, rect: [f64; 4]) -> FormField {
        FormField {
            name: name.into(),
            obj: pdfcraft_cos::ObjRef::new(4, 0),
            kind: FormFieldKind::Text,
            value: Vec::new(),
            default: Vec::new(),
            flags: 0,
            max_len: None,
            options: Vec::new(),
            selected: Vec::new(),
            single_value_is_array: false,
            da: String::new(),
            quadding: 0,
            tooltip: None,
            widgets: vec![pdfcraft_engine::FormWidget {
                mouse_up_script: None,
                obj: pdfcraft_cos::ObjRef::new(4, 0),
                page: Some(page),
                rect,
                on_state: None,
                state: None,
                tab: 0,
                locked: false,
                hidden: false,
                read_only: false,
                rotation: 0,
                caption: None,
                list: None,
                round: false,
            }],
            actions: Default::default(),
            button: None,
        }
    }

    /// A field copied on page 1 and pasted while page 3 is in view lands on page 3, at its own
    /// place; it used to go back onto page 1, out of sight (user report, 2026-11-30).
    #[test]
    fn copied_fields_paste_onto_the_page_in_view() {
        let form = vec![text_field("Name", 0, [100.0, 700.0, 250.0, 720.0])];
        let clip = vec![("Name".to_string(), 0)];
        assert_eq!(paste_targets(&clip, &form, 0, 2), vec![("Name".to_string(), 0, 2, [100.0, 700.0, 250.0, 720.0])]);
        // A second paste there steps on, so the copies don't stack.
        assert_eq!(paste_targets(&clip, &form, 1, 2)[0].3, [112.0, 688.0, 262.0, 708.0]);
        // On its own page the first copy already steps off the field.
        assert_eq!(paste_targets(&clip, &form, 0, 0), vec![("Name".to_string(), 0, 0, [112.0, 688.0, 262.0, 708.0])]);
    }

    #[test]
    fn corner_drags_stretch_freely_and_keep_proportions_with_shift() {
        let r = Rect::from_min_max(pos2(100.0, 100.0), pos2(196.0, 132.0));
        let free = dragged(r, Grab::Corner(false, false), vec2(24.0, 0.0), false);
        assert_eq!(free, Rect::from_min_max(pos2(100.0, 100.0), pos2(220.0, 132.0)));
        for (left, top) in [(true, true), (false, true), (true, false), (false, false)] {
            let d = vec2(if left { -48.0 } else { 48.0 }, 0.0);
            let out = dragged(r, Grab::Corner(left, top), d, true);
            assert!((out.width() / out.height() - 3.0).abs() < 0.001, "{left} {top}: {out:?}");
            // The opposite corner stays put.
            assert_eq!(if left { out.max.x } else { out.min.x }, if left { r.max.x } else { r.min.x });
            assert_eq!(if top { out.max.y } else { out.min.y }, if top { r.max.y } else { r.min.y });
        }
        assert_eq!(dragged(r, Grab::Move(None), vec2(5.0, 6.0), false), r.translate(vec2(5.0, 6.0)));
    }

    /// A field dragged past its page's edge stays on its page (Thai edition): before, it was saved
    /// off the page, drawn over the next one where no click could reach it.
    #[test]
    fn a_field_dragged_past_the_page_edge_stays_on_its_page() {
        let page = Rect::from_min_max(pos2(0.0, 0.0), pos2(600.0, 800.0));
        let r = Rect::from_min_max(pos2(100.0, 100.0), pos2(300.0, 120.0));
        // Inside the page nothing changes.
        assert_eq!(kept_on_page(r, page, Grab::Move(None)), r);
        // Moved above the top, past the bottom, the left and the right: slid back to the edge.
        let up = kept_on_page(r.translate(vec2(0.0, -300.0)), page, Grab::Move(None));
        assert_eq!(up, Rect::from_min_max(pos2(100.0, 0.0), pos2(300.0, 20.0)));
        let down = kept_on_page(r.translate(vec2(0.0, 900.0)), page, Grab::Move(None));
        assert_eq!(down, Rect::from_min_max(pos2(100.0, 780.0), pos2(300.0, 800.0)));
        let left = kept_on_page(r.translate(vec2(-150.0, 0.0)), page, Grab::Move(None));
        assert_eq!(left.min.x, 0.0);
        let right = kept_on_page(r.translate(vec2(500.0, 0.0)), page, Grab::Move(None));
        assert_eq!(right.max.x, 600.0);
        assert_eq!(right.size(), r.size());
        // A stretch stops at the edge.
        let stretched = dragged(r, Grab::Corner(false, false), vec2(0.0, 900.0), false);
        assert_eq!(kept_on_page(stretched, page, Grab::Corner(false, false)), Rect::from_min_max(r.min, pos2(300.0, 800.0)));
        // The drop goes through it: a drag far above the page lands on the page.
        let dropped = kept_on_page(dragged(r, Grab::Move(None), vec2(0.0, -500.0), false), page, Grab::Move(None));
        assert!(page.contains_rect(dropped), "{dropped:?}");
    }

    /// Pasted fields whose place is off screen come to the middle of the part of the page in view
    /// (Thai edition): a field copied from the foot of one page and pasted while the top of the
    /// next shows landed at that page's foot, out of sight, and seemed not pasted at all.
    #[test]
    fn pasted_fields_off_screen_come_into_view() {
        let page = Rect::from_min_max(pos2(0.0, 0.0), pos2(600.0, 800.0));
        let visible = Rect::from_min_max(pos2(0.0, 0.0), pos2(600.0, 300.0));
        let seen = [Rect::from_min_max(pos2(100.0, 100.0), pos2(300.0, 120.0))];
        assert_eq!(into_view(&seen, visible, page), vec2(0.0, 0.0), "in view: where they are");
        let edge = [Rect::from_min_max(pos2(100.0, 290.0), pos2(300.0, 310.0))];
        assert_eq!(into_view(&edge, visible, page), vec2(0.0, 0.0), "partly in view: where they are");
        let foot = [Rect::from_min_max(pos2(100.0, 760.0), pos2(300.0, 780.0)), Rect::from_min_max(pos2(100.0, 700.0), pos2(200.0, 720.0))];
        let shift = into_view(&foot, visible, page);
        let moved: Vec<Rect> = foot.iter().map(|r| r.translate(shift)).collect();
        assert!(moved.iter().all(|r| visible.contains_rect(*r)), "{moved:?}");
        assert_eq!(moved[0].min - moved[1].min, foot[0].min - foot[1].min, "together, as copied");
    }

    /// Shift keeps a move to one axis: whichever the drag has gone further along, so the field
    /// follows the pointer's main direction and never drifts on the other.
    #[test]
    fn shift_keeps_a_move_horizontal_or_vertical() {
        let r = Rect::from_min_max(pos2(100.0, 100.0), pos2(196.0, 132.0));
        assert_eq!(dragged(r, Grab::Move(None), vec2(40.0, 6.0), true), r.translate(vec2(40.0, 0.0)), "mostly right");
        assert_eq!(dragged(r, Grab::Move(None), vec2(-40.0, 6.0), true), r.translate(vec2(-40.0, 0.0)), "mostly left");
        assert_eq!(dragged(r, Grab::Move(None), vec2(5.0, -30.0), true), r.translate(vec2(0.0, -30.0)), "mostly up");
        assert_eq!(dragged(r, Grab::Move(None), vec2(-5.0, 30.0), true), r.translate(vec2(0.0, 30.0)), "mostly down");
        // Releasing Shift moves freely again.
        assert_eq!(dragged(r, Grab::Move(None), vec2(40.0, 6.0), false), r.translate(vec2(40.0, 6.0)));
        // A chosen axis holds even where the drag has gone further along the other one.
        assert_eq!(dragged(r, Grab::Move(Some(Axis::Horizontal)), vec2(40.0, 60.0), true), r.translate(vec2(40.0, 0.0)));
        assert_eq!(dragged(r, Grab::Move(Some(Axis::Vertical)), vec2(60.0, 40.0), true), r.translate(vec2(0.0, 40.0)));
        assert_eq!(dragged(r, Grab::Move(Some(Axis::Vertical)), vec2(60.0, 40.0), false), r.translate(vec2(60.0, 40.0)));
    }

    /// The axis is chosen once the drag has gone a few pixels with Shift held, kept while Shift
    /// stays down whichever way the drag then turns, and freed when Shift is let go.
    #[test]
    fn a_shift_move_locks_its_axis_until_shift_is_let_go() {
        assert_eq!(lock_axis(None, vec2(2.0, 1.0), true), None, "not yet past the jitter");
        let axis = lock_axis(None, vec2(40.0, 0.0), true);
        assert_eq!(axis, Some(Axis::Horizontal));
        assert_eq!(lock_axis(axis, vec2(40.0, 42.0), true), axis, "crossing the diagonal keeps it");
        assert_eq!(lock_axis(axis, vec2(0.0, 300.0), true), axis);
        assert_eq!(lock_axis(axis, vec2(40.0, 42.0), false), None, "Shift let go frees it");
        assert_eq!(lock_axis(None, vec2(40.0, 42.0), true), Some(Axis::Vertical), "and pressing it again chooses afresh");
        assert_eq!(lock_axis(None, vec2(f32::NAN, 0.0), true), None, "a non-finite delta chooses nothing");
    }

    #[test]
    fn tab_badge_rect_tracks_dragged_rect_and_clamps_to_page_edges() {
        let page = Rect::from_min_size(pos2(10.0, 20.0), vec2(100.0, 80.0));
        let widget = Rect::from_min_size(pos2(30.0, 40.0), vec2(20.0, 15.0));
        let size = vec2(24.0, 14.0);
        let original = tab_badge_rect(widget, page, size).unwrap();
        let moved = dragged(widget, Grab::Move(None), vec2(12.0, 8.0), false);
        assert_eq!(tab_badge_rect(moved, page, size).unwrap().min, original.min + vec2(12.0, 8.0));

        let near_edge = Rect::from_min_size(pos2(100.0, 95.0), vec2(8.0, 8.0));
        let badge = tab_badge_rect(near_edge, page, size).unwrap();
        assert!(page.contains_rect(badge));
    }

    #[test]
    fn tab_badge_is_omitted_when_it_cannot_fit_on_the_page() {
        let page = Rect::from_min_size(pos2(10.0, 20.0), vec2(20.0, 12.0));
        let widget = Rect::from_min_size(pos2(10.0, 20.0), vec2(4.0, 4.0));
        assert_eq!(tab_badge_rect(widget, page, vec2(24.0, 14.0)), None);
    }

    #[test]
    fn tab_badges_near_the_right_edge_do_not_overlap() {
        let page = Rect::from_min_size(pos2(10.0, 20.0), vec2(100.0, 80.0));
        let size = vec2(24.0, 14.0);
        let first_widget = Rect::from_min_size(pos2(104.0, 45.0), vec2(8.0, 8.0));
        let second_widget = Rect::from_min_size(pos2(106.0, 45.0), vec2(8.0, 8.0));
        let first = place_tab_badge(first_widget, page, size, &[]).unwrap();
        let second = place_tab_badge(second_widget, page, size, &[first]).unwrap();
        assert!(!first.intersects(second), "{first:?} overlaps {second:?}");
        assert!(page.contains_rect(first) && page.contains_rect(second));
    }
}
