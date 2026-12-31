//! What the Preview pane shows, without Windows: the pages one under the other, scrolling, zooming,
//! the small bar over them, and the friendly screens for files that can't be shown. It draws into
//! plain pixels and says which text goes where; `preview_com` puts both on the window.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use pdfcraft_render::{OpenError, PageRenderer, RenderConfig, RenderRequest, RequestKind, check_pages};

mod art;

/// Space around and between pages, in units of 1/96 inch like every size here before `dip`.
const GAP: f64 = 12.0;
/// One step of the wheel, and of an arrow key.
const WHEEL_STEP: f64 = 120.0;
const KEY_STEP: f64 = 48.0;
const ZOOM_STEP: f64 = 1.2;
/// Zoom limits, as a share of the page's real size.
const ZOOM: (f64, f64) = (0.1, 5.0);
/// The width of the pane is filled up to this share of the real size, so a wide pane stays readable.
const FIT_MOST: f64 = 1.5;
/// Pixels drawn for one page at most; past it the picture is enlarged.
const MAX_PIXELS: f64 = 8_000_000.0;
/// The scroll bars' thickness and shortest thumb.
const BAR: f64 = 14.0;
const THUMB: f64 = 32.0;
/// As deep as the program's main thread on Windows allows, for nested page content.
const STACK: usize = 8 << 20;

/// Pages to draw, each with its scale in pixels a point, the most wanted first.
pub type Wanted = Vec<(usize, f32)>;

/// Why a file has no pages to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    Password,
    Damaged,
    TooLarge,
}

/// Rows from the top, one `0x00RRGGBB` word a pixel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u32>,
}

/// News from the drawing thread.
#[derive(Debug)]
pub enum Event {
    /// The pages' sizes in points.
    Opened(Vec<(f32, f32)>),
    Failed(Trouble),
    /// `None`: the page can't be drawn.
    Page {
        page: usize,
        scale: f32,
        picture: Option<Picture>,
    },
}

/// Opens the file and draws pages on a thread of its own, so the window never waits. It ends once
/// the sender returned here is dropped and the page being drawn is finished.
pub fn start(pdf: Vec<u8>, tell: impl Fn(Event) + Send + 'static) -> Option<Sender<Wanted>> {
    let (want, wanted) = channel();
    std::thread::Builder::new().name("maewpdf-preview".into()).stack_size(STACK).spawn(move || work(pdf, &wanted, &tell)).ok()?;
    Some(want)
}

fn work(pdf: Vec<u8>, wanted: &Receiver<Wanted>, tell: &impl Fn(Event)) {
    let pdf = Arc::new(pdf);
    // For the screen only, like the viewer: installed CJK faces may stand in for missing ones.
    let mut renderer = PageRenderer::new(pdf.clone(), RenderConfig::default().on_screen());
    let sizes: Vec<_> = (0..renderer.page_count()).map(|p| renderer.page_size(p).unwrap_or((612.0, 792.0))).collect();
    if sizes.is_empty() {
        let locked = matches!(check_pages(pdf, None, 1), Err(OpenError::NeedsPassword | OpenError::WrongPassword));
        return tell(Event::Failed(if locked { Trouble::Password } else { Trouble::Damaged }));
    }
    tell(Event::Opened(sizes));
    while let Ok(mut list) = wanted.recv() {
        loop {
            // What is asked for now replaces what was asked for before.
            while let Ok(newer) = wanted.try_recv() {
                list = newer;
            }
            if list.is_empty() {
                break;
            }
            let (page, scale) = list.remove(0);
            let drawn = renderer.render(RenderRequest { page, kind: RequestKind::Pixels, tile: None, scale, tag: 0, preview: false });
            let (width, height) = (drawn.width as usize, drawn.height as usize);
            let good = drawn.error.is_none() && width > 0 && height > 0 && drawn.rgba.len() == width * height * 4;
            let picture = good.then(|| Picture {
                width,
                height,
                pixels: drawn.rgba.as_chunks::<4>().0.iter().map(|&[r, g, b, _]| u32::from_be_bytes([0, r, g, b])).collect(),
            });
            tell(Event::Page { page, scale, picture });
        }
    }
}

/// One piece of a line of text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub text: String,
    pub bold: bool,
    pub color: u32,
}

/// A line of text, centred in its box (left, top, right, bottom).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub area: [i32; 4],
    pub height: i32,
    pub runs: Vec<Run>,
}

/// A scroll bar: its track (left, top, right, bottom), its thumb, and how far the pages move for a
/// pixel of the thumb.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Bar {
    track: [i32; 4],
    thumb: [i32; 4],
    pace: f64,
}

/// What the pointer holds, with where it was taken and the scroll then.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Hold {
    Page((i32, i32), (f64, f64)),
    Thumb { down: bool, from: (i32, i32), scroll: (f64, f64), pace: f64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    Home,
    End,
    ZoomIn,
    ZoomOut,
    Fit,
}

/// How the pane looks to the person using it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    pub dark: bool,
    pub thai: bool,
    /// Pixels in an inch, 96 for a screen at 100%.
    pub dpi: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Button {
    Out,
    In,
    Fit,
}

/// A part of the bar over the pages: its box, and its button if it is one.
type Part = ([i32; 4], Option<Button>);

struct Drawn {
    scale: f32,
    /// `None`: tried, and it can't be drawn.
    picture: Option<Picture>,
}

enum Showing {
    Opening,
    Trouble(Trouble),
    Pages,
}

pub struct View {
    look: Look,
    window: (i32, i32),
    showing: Showing,
    sizes: Vec<(f32, f32)>,
    /// Each page's top at the current scale, and after the last one the whole height.
    tops: Vec<f64>,
    widest: f64,
    /// The page width that fills the pane: most pages', so one wide page doesn't make all of them small.
    usual: f64,
    /// Pixels a point; `None` follows the pane's width.
    zoom: Option<f64>,
    scale: f64,
    scroll: (f64, f64),
    drawn: HashMap<usize, Drawn>,
    asked: Wanted,
    pointer: Option<(i32, i32)>,
    held: Option<Hold>,
}

impl View {
    pub fn new(look: Look) -> Self {
        Self {
            look,
            window: (0, 0),
            showing: Showing::Opening,
            sizes: Vec::new(),
            tops: vec![0.0],
            widest: 1.0,
            usual: 1.0,
            zoom: None,
            scale: 1.0,
            scroll: (0.0, 0.0),
            drawn: HashMap::new(),
            asked: Vec::new(),
            pointer: None,
            held: None,
        }
    }

    fn dip(&self, v: f64) -> f64 {
        v * f64::from(self.look.dpi.clamp(48, 960)) / 96.0
    }

    fn pages(&self) -> bool {
        matches!(self.showing, Showing::Pages)
    }

    pub fn set_look(&mut self, look: Look) {
        self.look = look;
        self.lay_out();
    }

    pub fn resize(&mut self, width: i32, height: i32) {
        let anchor = self.anchor((0.0, 0.0));
        self.window = (width.max(0), height.max(0));
        self.lay_out();
        self.keep(anchor, (0.0, 0.0));
    }

    pub fn take(&mut self, event: Event) {
        match event {
            Event::Opened(sizes) => {
                self.sizes = sizes;
                self.widest = self.sizes.iter().fold(1.0, |w, s| f64::max(w, f64::from(s.0)));
                let mut widths: Vec<_> = self.sizes.iter().map(|s| f64::from(s.0)).collect();
                widths.sort_by(f64::total_cmp);
                self.usual = widths.get(widths.len() / 2).copied().filter(|m| self.widest > m * 1.1).unwrap_or(self.widest).max(1.0);
                self.showing = if self.sizes.is_empty() { Showing::Trouble(Trouble::Damaged) } else { Showing::Pages };
                self.lay_out();
            }
            Event::Failed(trouble) => self.showing = Showing::Trouble(trouble),
            Event::Page { page, scale, picture } => {
                // Done, so what is left of the list is still what was asked for.
                self.asked.retain(|&(p, s)| p != page || s != scale);
                self.drawn.insert(page, Drawn { scale, picture });
            }
        }
    }

    /// The part of the window beside the scroll bars.
    fn sight(&self) -> (f64, f64) {
        let bar = |shown: bool| if shown { self.bar() } else { 0 };
        let (v, h) = self.bars_shown();
        (f64::from((self.window.0 - bar(v)).max(0)), f64::from((self.window.1 - bar(h)).max(0)))
    }

    fn bar(&self) -> i32 {
        self.dip(BAR).round() as i32
    }

    fn bars_shown(&self) -> (bool, bool) {
        let wide = self.pages() && self.whole().0 >= f64::from(self.window.0 - self.bar()) + 1.0;
        // Always there with pages, so showing it never changes the width the pages are fitted to.
        (self.pages(), wide)
    }

    fn real(&self) -> f64 {
        self.dip(96.0) / 72.0
    }

    fn lay_out(&mut self) {
        let gap = self.dip(GAP);
        let real = self.real();
        let fit = (f64::from(self.window.0 - self.bar()) - 2.0 * gap) / self.usual;
        self.scale = self.zoom.unwrap_or_else(|| fit.min(real * FIT_MOST)).clamp(real * ZOOM.0.min(0.02), real * ZOOM.1);
        self.tops.clear();
        let mut y = gap;
        for &(_, h) in &self.sizes {
            self.tops.push(y);
            y += (f64::from(h) * self.scale).ceil() + gap;
        }
        self.tops.push(y);
        self.settle();
    }

    fn whole(&self) -> (f64, f64) {
        (self.widest * self.scale + 2.0 * self.dip(GAP), self.tops.last().copied().unwrap_or(0.0))
    }

    /// Following the pane's width, the pages stand in the middle of it.
    fn settle(&mut self) {
        if self.zoom.is_none() {
            self.scroll.0 = (self.whole().0 - self.sight().0) / 2.0;
        }
        self.clamp();
    }

    fn clamp(&mut self) {
        let (whole, sight) = (self.whole(), self.sight());
        self.scroll.0 = self.scroll.0.clamp(0.0, (whole.0 - sight.0).max(0.0)).round();
        self.scroll.1 = self.scroll.1.clamp(0.0, (whole.1 - sight.1).max(0.0)).round();
    }

    /// The page at a height of the whole, counted from the top.
    fn page_at(&self, y: f64) -> usize {
        self.tops.partition_point(|&t| t <= y).saturating_sub(1).min(self.sizes.len().saturating_sub(1))
    }

    /// What is under a point of the window: the page, and how far into it as a share of its size.
    fn anchor(&self, at: (f64, f64)) -> Option<(usize, f64, f64)> {
        if !self.pages() {
            return None;
        }
        let page = self.page_at(self.scroll.1 + at.1);
        let height = f64::from(self.sizes.get(page)?.1) * self.scale;
        let across = (self.scroll.0 + at.0) / self.whole().0.max(1.0);
        Some((page, across, (self.scroll.1 + at.1 - self.tops.get(page)?) / height.max(1.0)))
    }

    /// Scrolls so that what was under the point is under it again.
    fn keep(&mut self, anchor: Option<(usize, f64, f64)>, at: (f64, f64)) {
        let Some((page, across, down)) = anchor else { return };
        let (Some(&(_, h)), Some(&top)) = (self.sizes.get(page), self.tops.get(page)) else { return };
        self.scroll = (across * self.whole().0 - at.0, top + down * f64::from(h) * self.scale - at.1);
        self.settle();
    }

    fn zoom_to(&mut self, zoom: Option<f64>, at: (f64, f64)) {
        let anchor = self.anchor(at);
        let real = self.real();
        self.zoom = zoom.map(|z| z.clamp(real * ZOOM.0, real * ZOOM.1));
        self.lay_out();
        self.keep(anchor, at);
    }

    fn middle(&self) -> (f64, f64) {
        let (w, h) = self.sight();
        (w / 2.0, h / 2.0)
    }

    /// The wheel, in notches (up is positive).
    pub fn wheel(&mut self, notches: f64, sideways: bool, zoom: bool, at: (i32, i32)) {
        if !self.pages() || !notches.is_finite() {
            return;
        }
        if zoom {
            self.zoom_to(Some(self.scale * ZOOM_STEP.powf(notches.clamp(-20.0, 20.0))), (f64::from(at.0), f64::from(at.1)));
        } else if sideways {
            self.scroll.0 += notches * self.dip(WHEEL_STEP);
            self.clamp();
        } else {
            self.scroll.1 -= notches * self.dip(WHEEL_STEP);
            self.clamp();
        }
    }

    pub fn key(&mut self, key: Key) {
        if !self.pages() {
            return;
        }
        let (step, screen) = (self.dip(KEY_STEP), (self.sight().1 - self.dip(KEY_STEP)).max(self.dip(KEY_STEP)));
        match key {
            Key::Up => self.scroll.1 -= step,
            Key::Down => self.scroll.1 += step,
            Key::Left => self.scroll.0 -= step,
            Key::Right => self.scroll.0 += step,
            Key::PageUp => self.scroll.1 -= screen,
            Key::PageDown => self.scroll.1 += screen,
            Key::Home => self.scroll.1 = 0.0,
            Key::End => self.scroll.1 = self.whole().1,
            Key::ZoomIn => return self.zoom_to(Some(self.scale * ZOOM_STEP), self.middle()),
            Key::ZoomOut => return self.zoom_to(Some(self.scale / ZOOM_STEP), self.middle()),
            Key::Fit => return self.zoom_to(None, self.middle()),
        }
        self.clamp();
    }

    /// The scroll bars, across and down.
    fn bars(&self) -> (Option<Bar>, Option<Bar>) {
        let (whole, sight, shown) = (self.whole(), self.sight(), self.bars_shown());
        let bar = |whole: f64, sight: f64, at: f64, place: fn(i32, i32, i32, i32) -> [i32; 4], edge: i32| {
            let room = whole - sight;
            if room < 1.0 || sight < 1.0 {
                return None;
            }
            let length = (sight * sight / whole).max(self.dip(THUMB)).min(sight);
            let start = (at / room * (sight - length)).round();
            let inset = self.dip(3.0).round() as i32;
            Some(Bar {
                track: place(0, sight as i32, edge, edge + self.bar()),
                thumb: place(start as i32, (start + length) as i32, edge + inset, edge + self.bar() - inset),
                pace: room / (sight - length).max(1.0),
            })
        };
        let across = shown.1.then(|| bar(whole.0, sight.0, self.scroll.0, |a, b, c, d| [a, c, b, d], sight.1 as i32)).flatten();
        let down = shown.0.then(|| bar(whole.1, sight.1, self.scroll.1, |a, b, c, d| [c, a, d, b], sight.0 as i32)).flatten();
        (across, down)
    }

    /// The bar over the pages: its box, and the buttons in it.
    fn tools(&self) -> Option<([i32; 4], Vec<Part>)> {
        let sight = self.sight();
        if !self.pages() || sight.1 < self.dip(120.0) {
            return None;
        }
        // Page number, −, percent, +, fit. In a narrow pane the number and the fit button go first.
        let all = [(76.0, None), (36.0, Some(Button::Out)), (52.0, None), (36.0, Some(Button::In)), (56.0, Some(Button::Fit))];
        let parts = if sight.0 >= self.dip(280.0) {
            &all[..]
        } else if sight.0 >= self.dip(150.0) {
            &all[1..4]
        } else {
            return None;
        };
        let px = |v: f64| self.dip(v).round() as i32;
        let width: i32 = parts.iter().map(|p| px(p.0)).sum();
        let (left, top) = ((sight.0 as i32 - width) / 2, sight.1 as i32 - px(36.0) - px(14.0));
        let mut x = left;
        let boxes = parts.iter().map(|&(w, button)| {
            let area = [x, top, x + px(w), top + px(36.0)];
            x = area[2];
            (area, button)
        });
        let boxes = boxes.collect();
        Some(([left, top, left + width, top + px(36.0)], boxes))
    }

    fn button_at(&self, at: (i32, i32)) -> Option<Button> {
        self.tools()?.1.into_iter().find(|(area, _)| inside(*area, at))?.1
    }

    /// The pointer moved, or left the window. Whether the window must be drawn again.
    pub fn point(&mut self, at: Option<(i32, i32)>) -> bool {
        let before = self.pointer.and_then(|p| self.button_at(p));
        self.pointer = at;
        let Some(at) = at else { return before.is_some() };
        let moved = |from: (i32, i32)| (f64::from(at.0) - f64::from(from.0), f64::from(at.1) - f64::from(from.1));
        match self.held {
            Some(Hold::Page(from, scroll)) => self.scroll = (scroll.0 - moved(from).0, scroll.1 - moved(from).1),
            Some(Hold::Thumb { down: true, from, scroll, pace }) => self.scroll.1 = scroll.1 + moved(from).1 * pace,
            Some(Hold::Thumb { down: false, from, scroll, pace }) => self.scroll.0 = scroll.0 + moved(from).0 * pace,
            None => return before != self.button_at(at),
        }
        self.clamp();
        true
    }

    pub fn press(&mut self, at: (i32, i32)) {
        if !self.pages() {
            return;
        }
        let bars = self.bars();
        for (bar, down) in [(bars.0, false), (bars.1, true)] {
            let Some(bar) = bar.filter(|b| inside(b.track, at)) else { continue };
            let (point, start, end) = if down { (at.1, bar.thumb[1], bar.thumb[3]) } else { (at.0, bar.thumb[0], bar.thumb[2]) };
            if (start..end).contains(&point) {
                self.held = Some(Hold::Thumb { down, from: at, scroll: self.scroll, pace: bar.pace });
            } else if down {
                self.key(if point < start { Key::PageUp } else { Key::PageDown });
            } else {
                let screen = self.sight().0 * 0.9;
                self.scroll.0 += if point < start { -screen } else { screen };
                self.clamp();
            }
            return;
        }
        match self.button_at(at) {
            Some(Button::Out) => self.key(Key::ZoomOut),
            Some(Button::In) => self.key(Key::ZoomIn),
            Some(Button::Fit) => self.key(Key::Fit),
            None if !self.tools().is_some_and(|(area, _)| inside(area, at)) => self.held = Some(Hold::Page(at, self.scroll)),
            None => {}
        }
    }

    pub fn release(&mut self) {
        self.held = None;
    }

    fn in_sight(&self) -> std::ops::Range<usize> {
        if !self.pages() {
            return 0..0;
        }
        self.page_at(self.scroll.1)..self.page_at(self.scroll.1 + self.sight().1) + 1
    }

    fn drawing_scale(&self, page: usize) -> f32 {
        let (w, h) = self.sizes.get(page).map_or((1.0, 1.0), |s| (f64::from(s.0), f64::from(s.1)));
        self.scale.min((MAX_PIXELS / (w * h).max(1.0)).sqrt()) as f32
    }

    /// The pages to draw now, the ones in sight first, when that changed since it was last asked.
    /// Pictures of pages far from sight are let go.
    pub fn wanted(&mut self) -> Option<Wanted> {
        let sight = self.in_sight();
        if sight.is_empty() || self.sight().0 < 1.0 {
            return None;
        }
        let near: Vec<_> = sight.clone().chain([sight.end]).chain(sight.start.checked_sub(1)).filter(|&p| p < self.sizes.len()).collect();
        let kept: HashSet<_> = near.iter().copied().collect();
        self.drawn.retain(|page, _| kept.contains(page));
        let list: Vec<_> = near
            .into_iter()
            .map(|page| (page, self.drawing_scale(page)))
            .filter(|(page, scale)| self.drawn.get(page).is_none_or(|d| (d.scale - scale).abs() > scale * 0.002))
            .collect();
        (list != self.asked).then(|| {
            self.asked.clone_from(&list);
            list
        })
    }

    fn colors(&self) -> Colors {
        match (self.look.dark, self.pages()) {
            (true, _) => Colors {
                back: 0x2F_2F31,
                text: 0xFF_FFFF,
                soft: 0xC4_C4C8,
                tool: 0x1C_1C1F,
                line: 0x55_555B,
                hover: 0x3A_3A40,
                thumb: 0x8A_8A90,
                edge: None,
            },
            (false, pages) => Colors {
                back: if pages { 0xE4_E5E9 } else { 0xF7_F7F8 },
                text: 0x1B_1B1B,
                soft: 0x55_565A,
                tool: 0xFF_FFFF,
                line: 0xB9_BAC1,
                hover: 0xE9_EAEE,
                thumb: 0x8C_8D94,
                edge: Some(0xC4_C4C4),
            },
        }
    }

    /// The pane as it looks now, `width` × `height` pixels, and the text to write on it.
    pub fn paint(&self, width: usize, height: usize) -> (Picture, Vec<Line>) {
        let colors = self.colors();
        let mut out = Picture { width, height, pixels: vec![colors.back; width.saturating_mul(height)] };
        let mut lines = Vec::new();
        match self.showing {
            Showing::Opening => lines.push(self.line(
                [0, 0, width as i32, height as i32],
                17.0,
                vec![(self.say("กำลังเปิดไฟล์…", "Opening the file…"), false, colors.soft)],
            )),
            Showing::Trouble(trouble) => self.paint_trouble(trouble, &mut out, &mut lines),
            Showing::Pages => {
                self.paint_pages(&mut out, &mut lines);
                self.paint_tools(&mut out, &mut lines);
                self.paint_bars(&mut out);
            }
        }
        (out, lines)
    }

    fn say(&self, thai: &str, english: &str) -> String {
        if self.look.thai { thai } else { english }.to_owned()
    }

    fn line(&self, area: [i32; 4], size: f64, runs: Vec<(String, bool, u32)>) -> Line {
        let runs = runs.into_iter().map(|(text, bold, color)| Run { text, bold, color }).collect();
        Line { area, height: (self.dip(size).round() as i32).max(1), runs }
    }

    fn page_box(&self, page: usize) -> Option<[i32; 4]> {
        let (&(w, h), &top) = (self.sizes.get(page)?, self.tops.get(page)?);
        let (w, h) = ((f64::from(w) * self.scale).ceil(), (f64::from(h) * self.scale).ceil());
        let left = ((self.whole().0.max(self.sight().0) - w) / 2.0 - self.scroll.0).round();
        let top = (top - self.scroll.1).round();
        Some([left as i32, top as i32, (left + w) as i32, (top + h) as i32])
    }

    fn paint_pages(&self, out: &mut Picture, lines: &mut Vec<Line>) {
        let colors = self.colors();
        for page in self.in_sight() {
            let Some(area) = self.page_box(page) else { continue };
            if let Some(edge) = colors.edge {
                out.fill([area[0] - 1, area[1] - 1, area[2] + 1, area[3] + 1], edge);
            }
            out.fill(area, 0xFF_FFFF);
            match self.drawn.get(&page) {
                Some(Drawn { picture: Some(picture), .. }) => out.put(picture, area),
                Some(Drawn { picture: None, .. }) => {
                    lines.push(self.line(area, 15.0, vec![(self.say("แสดงหน้านี้ไม่ได้", "This page can't be shown"), false, 0x55_565A)]));
                }
                None => {}
            }
        }
    }

    fn paint_tools(&self, out: &mut Picture, lines: &mut Vec<Line>) {
        let Some((area, parts)) = self.tools() else { return };
        let colors = self.colors();
        let round = self.dip(10.0);
        out.round(area, round, colors.line);
        let one = self.dip(1.0).round().max(1.0) as i32;
        out.round([area[0] + one, area[1] + one, area[2] - one, area[3] - one], round - f64::from(one), colors.tool);
        let hover = self.pointer.and_then(|p| self.button_at(p));
        let inset = self.dip(4.0).round() as i32;
        for (i, (part, button)) in parts.iter().enumerate() {
            if button.is_some() && *button == hover {
                out.round([part[0] + inset, part[1] + inset, part[2] - inset, part[3] - inset], self.dip(6.0), colors.hover);
            }
            let text = match button {
                Some(Button::Out | Button::In) => {
                    let (cx, cy) = ((part[0] + part[2]) / 2, (part[1] + part[3]) / 2);
                    let (arm, thick) = (self.dip(6.0).round() as i32, (self.dip(1.6).round() as i32).max(1));
                    out.fill([cx - arm, cy - thick / 2, cx + arm, cy - thick / 2 + thick], colors.text);
                    if *button == Some(Button::In) {
                        out.fill([cx - thick / 2, cy - arm, cx - thick / 2 + thick, cy + arm], colors.text);
                    }
                    continue;
                }
                Some(Button::Fit) => self.say("พอดี", "Fit"),
                None if i == 0 => format!("{} / {}", self.page_at(self.scroll.1 + self.sight().1 / 3.0) + 1, self.sizes.len()),
                None => format!("{:.0}%", self.scale / self.real() * 100.0),
            };
            lines.push(self.line(*part, 14.0, vec![(text, false, colors.text)]));
        }
    }

    fn paint_bars(&self, out: &mut Picture) {
        let (colors, (w, h)) = (self.colors(), self.sight());
        let (vertical, across) = self.bars_shown();
        if vertical {
            out.fill([w as i32, 0, self.window.0, self.window.1], colors.back);
        }
        if across {
            out.fill([0, h as i32, self.window.0, self.window.1], colors.back);
        }
        let bars = self.bars();
        for bar in [bars.0, bars.1].into_iter().flatten() {
            out.round(bar.thumb, self.dip(4.0), colors.thumb);
        }
    }

    fn paint_trouble(&self, trouble: Trouble, out: &mut Picture, lines: &mut Vec<Line>) {
        let colors = self.colors();
        let (w, h) = (f64::from(self.window.0), f64::from(self.window.1));
        let brand = || ("MaewPDF".to_owned(), true, colors.text);
        let soft = |text: String| (text, false, colors.soft);
        let title = match trouble {
            Trouble::Password => self.say("ไฟล์นี้ล็อกไว้ด้วยรหัสผ่าน", "This file is locked with a password"),
            Trouble::Damaged => self.say("เปิดดูไฟล์นี้ไม่ได้", "This file can't be shown"),
            Trouble::TooLarge => self.say("ไฟล์นี้ใหญ่เกินไปสำหรับช่องนี้", "This file is too large for this pane"),
        };
        let body = match trouble {
            Trouble::Password => [
                vec![soft(self.say("ดับเบิลคลิกที่ไฟล์", "Double-click the file"))],
                vec![soft(self.say("เพื่อเปิดและใส่รหัสใน ", "to open it and type the password in ")), brand()],
            ],
            Trouble::Damaged => [
                vec![soft(self.say("ไฟล์อาจเสีย หรือยังดาวน์โหลดไม่ครบ", "It may be damaged, or not fully downloaded"))],
                vec![soft(self.say("ลองดับเบิลคลิกเพื่อเปิดใน ", "Double-click it to try opening it in ")), brand()],
            ],
            Trouble::TooLarge => {
                [vec![soft(self.say("ดับเบิลคลิกที่ไฟล์", "Double-click the file"))], vec![soft(self.say("เพื่อเปิดดูใน ", "to open it in ")), brand()]]
            }
        };
        // Text shrinks to a narrow pane, down to what can still be read.
        let room = (w / self.dip(1.0) - 24.0).max(1.0);
        let title_size = (room / breadth(&title)).clamp(12.0, 26.0);
        let longest = body.iter().map(|l| l.iter().map(|r| breadth(&r.0)).sum::<f64>()).fold(1.0, f64::max);
        let body_size = (room / longest).clamp(10.0, 17.0);
        let text = self.dip(title_size * 1.7 + body_size * 1.65 * 2.0);
        let gap = self.dip(28.0);
        let picture = art::scaled(trouble, self.dip(330.0).min(w - self.dip(32.0)).min(h - text - gap - self.dip(24.0)));
        let tall = picture.as_ref().map_or(0.0, |p| p.height as f64 + gap);
        let mut y = ((h - text - tall) / 2.0 - self.dip(12.0)).max(0.0);
        if let Some(picture) = picture {
            out.blend(&picture, ((w - picture.width as f64) / 2.0) as i32, y as i32);
            y += tall;
        }
        let mut write = |size: f64, spacing: f64, runs| {
            let next = y + self.dip(size * spacing);
            lines.push(self.line([0, y as i32, w as i32, next as i32], size, runs));
            y = next;
        };
        write(title_size, 1.7, vec![(title, true, colors.text)]);
        for runs in body {
            write(body_size, 1.65, runs);
        }
    }
}

struct Colors {
    back: u32,
    text: u32,
    soft: u32,
    tool: u32,
    line: u32,
    hover: u32,
    thumb: u32,
    edge: Option<u32>,
}

/// About how wide a text is, in its own height. Thai vowels and tone marks above and below take no
/// room of their own.
fn breadth(text: &str) -> f64 {
    text.chars().filter(|c| !matches!(*c, '\u{E31}' | '\u{E34}'..='\u{E3A}' | '\u{E47}'..='\u{E4E}')).count() as f64 * 0.56
}

fn inside(area: [i32; 4], (x, y): (i32, i32)) -> bool {
    x >= area[0] && x < area[2] && y >= area[1] && y < area[3]
}

/// `over` on `under`, 0 to 255 of it.
fn mix(under: u32, over: u32, much: u32) -> u32 {
    let much = much.min(255);
    let part = |shift: u32| {
        let (a, b) = (under >> shift & 0xFF, over >> shift & 0xFF);
        ((a * (255 - much) + b * much + 127) / 255) << shift
    };
    part(16) | part(8) | part(0)
}

impl Picture {
    /// The columns and rows of a box that are on the picture.
    fn on(&self, area: [i32; 4]) -> (std::ops::Range<usize>, std::ops::Range<usize>) {
        let cut = |v: i32, most: usize| usize::try_from(v).unwrap_or(0).min(most);
        let (left, top) = (cut(area[0], self.width), cut(area[1], self.height));
        (left..cut(area[2], self.width).max(left), top..cut(area[3], self.height).max(top))
    }

    fn row(&mut self, y: usize, columns: &std::ops::Range<usize>) -> &mut [u32] {
        let start = y * self.width;
        self.pixels.get_mut(start + columns.start..start + columns.end).unwrap_or_default()
    }

    fn fill(&mut self, area: [i32; 4], color: u32) {
        let (columns, rows) = self.on(area);
        for y in rows {
            self.row(y, &columns).fill(color);
        }
    }

    /// A picture stretched over a box; its nearest pixels when the sizes differ, which is only until
    /// the page is drawn at the new size.
    fn put(&mut self, from: &Picture, area: [i32; 4]) {
        let (columns, rows) = self.on(area);
        let (w, h) = (i64::from(area[2]) - i64::from(area[0]), i64::from(area[3]) - i64::from(area[1]));
        if w <= 0 || h <= 0 || from.width == 0 || from.height == 0 {
            return;
        }
        let source = |at: usize, start: i32, length: i64, have: usize| -> usize {
            let into = at as i64 - i64::from(start);
            // Rounding up a page's size may leave one pixel more or less; that isn't stretching.
            let have_i = have as i64;
            let at = if (length - have_i).abs() <= 1 { into } else { into * have_i / length };
            usize::try_from(at).unwrap_or(0).min(have - 1)
        };
        let across: Vec<usize> = columns.clone().map(|x| source(x, area[0], w, from.width)).collect();
        for y in rows {
            let start = source(y, area[1], h, from.height) * from.width;
            let Some(line) = from.pixels.get(start..start + from.width) else { continue };
            for (to, &x) in self.row(y, &columns).iter_mut().zip(&across) {
                *to = line.get(x).copied().unwrap_or(0xFF_FFFF);
            }
        }
    }

    /// A box with round corners and smooth edges.
    fn round(&mut self, area: [i32; 4], radius: f64, color: u32) {
        let (columns, rows) = self.on(area);
        let radius = radius.max(0.0);
        for y in rows {
            let first = columns.start;
            for (i, px) in self.row(y, &columns).iter_mut().enumerate() {
                let (x, y) = ((first + i) as f64 + 0.5, y as f64 + 0.5);
                let dx = (f64::from(area[0]) + radius - x).max(x - (f64::from(area[2]) - radius)).max(0.0);
                let dy = (f64::from(area[1]) + radius - y).max(y - (f64::from(area[3]) - radius)).max(0.0);
                let cover = if dx > 0.0 && dy > 0.0 { (radius - dx.hypot(dy) + 0.5).clamp(0.0, 1.0) } else { 1.0 };
                *px = mix(*px, color, (cover * 255.0) as u32);
            }
        }
    }

    /// A picture whose words' top byte says how much of it covers, put at a place.
    fn blend(&mut self, from: &Picture, left: i32, top: i32) {
        let area = [left, top, left.saturating_add(from.width as i32), top.saturating_add(from.height as i32)];
        let (columns, rows) = self.on(area);
        for y in rows {
            let from_row = (y as i64 - i64::from(top)) as usize * from.width;
            let skip = (columns.start as i64 - i64::from(left)) as usize;
            let Some(line) = from.pixels.get(from_row + skip..from_row + from.width) else { continue };
            for (to, &over) in self.row(y, &columns).iter_mut().zip(line) {
                *to = mix(*to, over & 0xFF_FFFF, over >> 24);
            }
        }
    }
}

#[cfg(test)]
mod tests;
