//! Thai edition: the content below a paragraph follows it when a rewrite makes it taller or shorter.
//!
//! A paragraph rewritten taller (more rows, a bigger or taller font) pushes what lies below it down
//! by as much as it grew, so its new rows don't draw over the next paragraph. Only what can be moved
//! moves: text, images and added items. A rule, a filled area or a comment that lies below it can't
//! be, so the push stops above it: what is between the paragraph and it moves, and when there isn't
//! room for that above it (or above the bottom of the page), nothing moves and the edit says so.
//!
//! What a paragraph pushed is remembered on its page (`/PCPushed`, see [`PUSHED_KEY`]), so when it
//! is rewritten shorter again, the content it pushed comes back up, by no more than it went down:
//! content that was never pushed stays where its author put it.

use pdfcraft_cos::{Document, Object};

use super::{TextLine, text_lines};
use crate::EditError;
use crate::objects::{ObjectKind, ObjectTarget};

/// The page dictionary key that remembers what each paragraph pushed: an array of
/// `[x y points]`, the paragraph's left edge, its first row's baseline and how far it pushed.
pub const PUSHED_KEY: &[u8] = b"PCPushed";

/// At most this many paragraphs' pushes are remembered on a page, so a hostile one stays bounded.
const MAX_REMEMBERED: usize = 256;

/// A paragraph that grows or shrinks by less than this (points) leaves the content below alone.
const STILL: f64 = 0.5;

/// A paragraph's own place, read before it is rewritten.
#[derive(Clone, Debug, PartialEq)]
pub struct ParagraphEnd {
    page: usize,
    left: f64,
    right: f64,
    /// Its first row's baseline: where it is found again after the rewrite.
    top_base: f64,
    /// Its last row's baseline: how far down it reaches.
    bottom_base: f64,
    /// Its text's box.
    rect: [f64; 4],
    /// Each row's baseline, top to bottom.
    rows: Vec<f64>,
    /// The bottom of the box it was given, when it has one of its own.
    frame_bottom: Option<f64>,
    size: f64,
}

impl ParagraphEnd {
    /// How far down it reaches, as a last row's baseline: its text's, or its box's when the box it
    /// was given ends lower (a box taller than its text, its text growing inside it, pushes nothing).
    fn reach(&self) -> f64 {
        let descent = (self.bottom_base - self.rect[1]).max(0.0);
        self.frame_bottom.map_or(self.bottom_base, |f| self.bottom_base.min(f + descent))
    }
}

/// What [`follow_paragraph`] did to the content below the paragraph.
#[derive(Clone, Debug, PartialEq)]
pub enum Followed {
    /// The paragraph reaches as far down as before, or nothing below it can follow.
    Still,
    /// The content below moved down by this much (points).
    Pushed(f64),
    /// The content it had pushed came back up by this much (points).
    Pulled(f64),
    /// The paragraph grew, but what lies below it couldn't be moved down: a rule, a filled area or
    /// a comment is in the way with no room above it, or the page ends. Nothing moved.
    Blocked,
}

/// The baselines of a row's lines, highest first.
fn baselines<'a>(row: &[usize], lines: &'a [TextLine]) -> impl Iterator<Item = f64> + 'a {
    row.iter().filter_map(|i| lines.get(*i)).map(|l| l.origin.baseline).filter(|b| b.is_finite()).collect::<Vec<_>>().into_iter()
}

fn end_of(page: usize, b: &super::TextBlock, lines: &[TextLine]) -> Option<ParagraphEnd> {
    if b.rotation.abs() > 0.01 || b.invisible || !b.rect.iter().all(|v| v.is_finite()) || !(b.size.is_finite() && b.size > 0.0) {
        return None;
    }
    let top_base = baselines(b.rows.first()?, lines).reduce(f64::max)?;
    let bottom_base = baselines(b.rows.last()?, lines).reduce(f64::min)?;
    let rows = b.rows.iter().take(4096).filter_map(|r| baselines(r, lines).reduce(f64::min)).collect();
    Some(ParagraphEnd {
        page,
        left: b.rect[0],
        right: b.rect[2],
        top_base,
        bottom_base,
        rect: b.rect,
        rows,
        frame_bottom: b.frame.map(|f| f[1]).filter(|v| v.is_finite()),
        size: b.size,
    })
}

/// Where paragraph `block` of `page` (an index into [`super::text_blocks`]) ends, before a rewrite of it,
/// or `None` when the content below can't follow it: turned or invisible text, or a turned page,
/// whose "below" isn't down the page.
pub fn paragraph_end(doc: &Document, page: usize, block: usize) -> Option<ParagraphEnd> {
    paragraph_end_with_lines(doc, page, block, &text_lines(doc, page).ok()?)
}

/// [`paragraph_end`] with the page's lines as just read from `doc` ([`text_lines`]), for a caller
/// that has read them already (Thai edition).
pub fn paragraph_end_with_lines(doc: &Document, page: usize, block: usize, lines: &[TextLine]) -> Option<ParagraphEnd> {
    let p = pdfcraft_model::pages(doc).into_iter().nth(page)?;
    if p.rotation(doc) != 0 {
        return None;
    }
    // The paragraphs as grouped, which is all [`end_of`] reads, and the same paragraphs in the same
    // order as [`super::text_blocks`]'s (Thai edition): that reads the page's lines again and looks for
    // its underlines, a sixth of a second of each edit on a long page.
    let blocks = super::group_blocks(lines);
    end_of(page, blocks.get(block)?, lines)
}

/// The amounts paragraphs of the page pushed, as `[x, y, points]`.
fn remembered(doc: &Document, dict: &pdfcraft_cos::Dict) -> Vec<[f64; 3]> {
    let Some(list) = dict.get(PUSHED_KEY).map(|o| doc.resolve(o)).and_then(|o| o.as_array().cloned()) else { return Vec::new() };
    list.iter()
        .take(MAX_REMEMBERED)
        .filter_map(|e| {
            let e = doc.resolve(e).as_array()?.clone();
            let [x, y, d] = e.as_slice() else { return None };
            let v = [x, y, d].map(|o| o.as_f64());
            let [Some(x), Some(y), Some(d)] = v else { return None };
            [x, y, d].iter().all(|v| v.is_finite()).then_some([x, y, d])
        })
        .collect()
}

/// Whether the remembered paragraph at `(x, y)` is the one at `left`, `top_base`.
fn same_place(e: &[f64; 3], left: f64, top_base: f64) -> bool {
    (e[0] - left).abs() <= 1.0 && (e[1] - top_base).abs() <= 1.0
}

fn overlaps(a: [f64; 2], b: [f64; 2]) -> bool {
    a[0].max(b[0]) < a[1].min(b[1]) - 0.5
}

/// Let the content below follow the paragraph `before` described, now that it has been rewritten:
/// pushed down by as much as it grew, or brought back up by as much as it shrank, but no further
/// than it was pushed (see the module). The graph is left untouched unless everything moved.
pub fn follow_paragraph(doc: &mut Document, before: &ParagraphEnd) -> Result<Followed, EditError> {
    let page = before.page;
    let p = pdfcraft_model::pages(doc).into_iter().nth(page).ok_or(EditError::NoSuchPage(page))?;
    let lines = text_lines(doc, page)?;
    // Grouped, as [`paragraph_end`] reads them: [`end_of`] is all they are read for.
    let blocks = super::group_blocks(&lines);
    // The rewritten paragraph: the one that starts where it started.
    let reach = before.size.max(1.0) * 0.6;
    let Some(after) = blocks
        .iter()
        .filter_map(|b| end_of(page, b, &lines))
        .filter(|a| (a.top_base - before.top_base).abs() <= reach && overlaps([a.left, a.right], [before.left, before.right]))
        .min_by(|a, b| {
            let d = |e: &ParagraphEnd| (e.top_base - before.top_base).abs() + (e.left - before.left).abs();
            d(a).total_cmp(&d(b))
        })
    else {
        return Ok(Followed::Still);
    };
    let grew = before.reach() - after.reach();
    let mut memory = remembered(doc, &p.dict);
    let pushed: f64 = memory.iter().filter(|e| same_place(e, before.left, before.top_base)).map(|e| e[2]).sum();
    let shift = if grew >= STILL {
        -grew
    } else if grew <= -STILL && pushed >= STILL {
        (-grew).min(pushed)
    } else {
        return Ok(Followed::Still);
    };
    let span = [before.left.min(after.left), before.right.max(after.right)];
    // What lies below the paragraph as it was: whatever starts under its last row.
    let below = |r: &[f64; 4]| r[3] < before.bottom_base && overlaps([r[0], r[2]], span);
    let objects = crate::objects::editable_objects(doc, page)?;
    let candidates: Vec<_> = objects.iter().filter(|o| below(&o.rect)).collect();
    if candidates.is_empty() {
        return Ok(Followed::Still);
    }
    // What can't move: drawn shapes and comments below, or round, the paragraph's bottom.
    let crop = p.crop(doc);
    let page_area = (crop[2] - crop[0]) * (crop[3] - crop[1]);
    // The paragraph's own underlines: rules just under one of its rows.
    let own = |r: &[f64; 4]| {
        r[3] - r[1] <= 2.5
            && [before, &after]
                .iter()
                .any(|e| r[0] < e.rect[2] && r[2] > e.rect[0] && e.rows.iter().any(|b| r[3] <= b + 0.5 && r[1] >= b - e.size * 0.4))
    };
    // A rule just under a text that moves is that text's underline, which moves with it.
    let underline = |r: &[f64; 4]| {
        r[3] - r[1] <= 2.5
            && candidates.iter().any(|o| {
                o.content_type == "text" && r[0] >= o.rect[0] - 2.0 && r[2] <= o.rect[2] + 2.0 && r[3] <= o.rect[3] && r[1] >= o.rect[1] - 2.0
            })
    };
    let mut fixed: Vec<[f64; 4]> = crate::shapes::reading_shapes(doc, page)?
        .into_iter()
        .map(|s| s.rect)
        .filter(|r| r.iter().all(|v| v.is_finite()))
        .filter(|r| (r[2] - r[0]) * (r[3] - r[1]) < page_area * 0.5)
        .filter(|r| !own(r) && !underline(r))
        .collect();
    fixed.extend(annotation_rects(doc, &p.dict));
    let mut floor = crop[1];
    for r in fixed.iter().filter(|r| overlaps([r[0], r[2]], span)) {
        if r[3] < before.bottom_base {
            floor = floor.max(r[3]);
        } else if r[1] < before.bottom_base {
            // Round the paragraph's bottom (a box drawn round it): its content stays inside it.
            floor = floor.max(r[1]);
        }
    }
    // What moves is what is above all of that; something that reaches across it stops it too.
    let mut moving: Vec<_> = candidates.clone();
    for _ in 0..8 {
        let reaching = moving.iter().filter(|o| o.rect[1] < floor - 0.01).map(|o| o.rect[3]).fold(f64::NEG_INFINITY, f64::max);
        if reaching > floor {
            floor = reaching;
        }
        let next: Vec<_> = moving.iter().copied().filter(|o| o.rect[1] >= floor - 0.01).collect();
        if next.len() == moving.len() {
            break;
        }
        moving = next;
    }
    moving.retain(|o| o.rect[1] >= floor - 0.01);
    if moving.is_empty() {
        return Ok(if shift < 0.0 { Followed::Blocked } else { Followed::Still });
    }
    let lowest = moving.iter().map(|o| o.rect[1]).fold(f64::INFINITY, f64::min);
    if shift < 0.0 && lowest + shift < floor {
        return Ok(Followed::Blocked);
    }
    let targets: Vec<ObjectTarget> = moving.iter().map(|o| o.target).collect();
    if targets.len() > crate::objects::MAX_MOVE_OBJECTS {
        return Ok(Followed::Blocked);
    }
    let mut work = doc.clone();
    if crate::objects::move_objects(&mut work, page, &targets, [0.0, shift]).is_err() {
        return Ok(if shift < 0.0 { Followed::Blocked } else { Followed::Still });
    }
    // Remember it: this paragraph's push, and the pushes of paragraphs that moved with it.
    let moved = |e: &[f64; 3]| {
        e[1] < before.bottom_base
            && e[1] >= floor
            && moving.iter().any(|o| {
                matches!(o.target.kind, ObjectKind::Text) && e[0] >= o.rect[0] - 1.0 && e[0] <= o.rect[2] && e[1] <= o.rect[3] && e[1] >= o.rect[1]
            })
    };
    for e in memory.iter_mut().filter(|e| !same_place(e, before.left, before.top_base) && moved(e)) {
        e[1] += shift;
    }
    memory.retain(|e| !same_place(e, before.left, before.top_base));
    let left = pushed - shift;
    if left >= STILL {
        memory.push([after.left, after.top_base, left]);
    }
    let r = |v: f64| Object::Real((v * 1000.0).round() / 1000.0);
    let list: Vec<Object> = memory.iter().take(MAX_REMEMBERED).map(|e| Object::Array(vec![r(e[0]), r(e[1]), r(e[2])])).collect();
    work.update_dict(p.obj, |d| {
        if list.is_empty() {
            d.remove(PUSHED_KEY);
        } else {
            d.set(PUSHED_KEY.to_vec(), Object::Array(list));
        }
    })?;
    *doc = work;
    Ok(if shift < 0.0 { Followed::Pushed(-shift) } else { Followed::Pulled(shift) })
}

/// The boxes of the page's comments, links and fields, which a push can't move.
fn annotation_rects(doc: &Document, page: &pdfcraft_cos::Dict) -> Vec<[f64; 4]> {
    let annots = page.get(b"Annots").map(|a| doc.resolve(a)).and_then(|a| a.as_array().cloned()).unwrap_or_default();
    annots
        .iter()
        .take(4096)
        .filter_map(|a| {
            let a = doc.resolve(a).as_dict()?.clone();
            if a.get(b"Subtype").and_then(|s| doc.resolve(s).as_name().map(<[u8]>::to_vec)).as_deref() == Some(b"Popup") {
                return None;
            }
            let rect = doc.resolve(a.get(b"Rect")?).as_array()?.clone();
            let [x0, y0, x1, y1] = rect.as_slice() else { return None };
            let v = [x0, y0, x1, y1].map(|o| doc.resolve(o).as_f64());
            let [Some(x0), Some(y0), Some(x1), Some(y1)] = v else { return None };
            let r = [x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)];
            r.iter().all(|v| v.is_finite()).then_some(r)
        })
        .collect()
}
