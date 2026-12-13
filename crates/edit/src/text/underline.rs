//! The underlines a rewrite draws under existing text (Thai edition). They are paths, not part of
//! the text, so each is tagged `/PCUnderline BMC … EMC` right after the text it underlines; the
//! next rewrite of that text (a new style, new words, deleting it, moving it) finds them there,
//! removes them with the text and draws them again only while the text stays underlined.

use std::collections::HashSet;
use std::ops::RangeInclusive;

use pdfcraft_content::Matrix;

use super::{Object, Op, TextLine};

/// At most this many rules other programs drew are read from a page, so a hostile one stays bounded.
const MAX_DRAWN: usize = 4096;

/// How deep `q` may nest while reading them (deeper saves are not tracked).
const MAX_SAVES: usize = 64;

/// A bar or stroke at most this thick (points) can be an underline.
const THIN: f64 = 2.0;

/// Thai edition: a thin horizontal rule a page draws apart from its text, as a word processor
/// underlines it (Word fills a bar a third of a point thick just under the baseline): the
/// operators from its path to its painting, and its box in default user space.
#[derive(Clone, Debug)]
pub(crate) struct Drawn {
    ops: RangeInclusive<usize>,
    rect: [f64; 4],
    /// The boxes of the lines it runs under ([`drawn_rules`]).
    crossed: Vec<[f64; 4]>,
}

/// The rules among `ops` that underline some of the page's `lines` ([`thin_rules`]): drawn just
/// under the baseline of the text they cross, and no wider than that text, all of the row's lines
/// together, by more than half an em at either end (a table's border runs on past it). A row of
/// several paragraphs underlined at once has one rule under them all.
pub(crate) fn drawn_rules(ops: &[Op], lines: &[TextLine]) -> Vec<Drawn> {
    let mut rules = thin_rules(ops);
    rules.retain_mut(|d| {
        let crossed: Vec<&TextLine> = lines.iter().filter(|l| under_line(d.rect, l)).collect();
        let Some(em) = crossed.iter().map(|l| l.size.max(1.0)).reduce(f64::max) else { return false };
        let x0 = crossed.iter().map(|l| l.rect[0]).fold(f64::INFINITY, f64::min);
        let x1 = crossed.iter().map(|l| l.rect[2]).fold(f64::NEG_INFINITY, f64::max);
        d.crossed = crossed.iter().map(|l| l.rect).collect();
        d.rect[0] >= x0 - 0.5 * em && d.rect[2] <= x1 + 0.5 * em
    });
    rules
}

/// The thin horizontal rules among `ops` that could underline text: a rectangle filled on its
/// own (`re` then `f`, `f*` or `F`), or a straight stroke (`m`, `l`, `S`), at most [`THIN`] thick
/// and longer than three times that, in an upright space. PdfCraft's own tagged underlines are
/// left to [`own_underlines`].
fn thin_rules(ops: &[Op]) -> Vec<Drawn> {
    let mut out = Vec::new();
    let mut ctm = Matrix::IDENTITY;
    let mut width = 1.0;
    let mut saved: Vec<(Matrix, f64)> = Vec::new();
    let mut lost = 0usize;
    // Marked content open here: whether each is PdfCraft's underline tag.
    let mut tags: Vec<bool> = Vec::new();
    for (i, op) in ops.iter().enumerate() {
        if out.len() >= MAX_DRAWN {
            break;
        }
        let next = |k: usize| i.checked_add(k).and_then(|j| ops.get(j));
        match op.op.as_slice() {
            b"q" => {
                if saved.len() < MAX_SAVES {
                    saved.push((ctm, width));
                } else {
                    lost = lost.saturating_add(1);
                }
            }
            b"Q" => {
                if lost > 0 {
                    lost -= 1;
                } else if let Some((m, w)) = saved.pop() {
                    (ctm, width) = (m, w);
                }
            }
            b"cm" => {
                if let Some(m) = Matrix::from_operands(&op.operands) {
                    ctm = m.then(&ctm);
                }
            }
            b"w" => {
                if let Some([w]) = op.nums::<1>() {
                    width = w;
                }
            }
            b"BMC" | b"BDC" => tags.push(is_tag(op)),
            b"EMC" => {
                tags.pop();
            }
            _ if tags.iter().any(|t| *t) || !upright(&ctm) => {}
            b"re" => {
                let filled = next(1).is_some_and(|f| matches!(f.op.as_slice(), b"f" | b"f*" | b"F"));
                if let (true, Some([x, y, w, h])) = (filled, op.nums::<4>()) {
                    let (a, b) = (ctm.apply(x, y), ctm.apply(x + w, y + h));
                    let rect = [a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)];
                    if let (Some(rect), Some(end)) = (thin(rect), i.checked_add(1)) {
                        out.push(Drawn { ops: i..=end, rect, crossed: Vec::new() });
                    }
                }
            }
            b"m" => {
                let line = next(1).filter(|l| l.is("l")).and_then(|l| l.nums::<2>());
                let stroked = next(2).is_some_and(|s| s.is("S"));
                if let (Some([x0, y0]), Some([x1, y1]), true) = (op.nums::<2>(), line, stroked) {
                    let (a, b) = (ctm.apply(x0, y0), ctm.apply(x1, y1));
                    let half = (width * ctm.0[3].abs()).max(0.0) / 2.0;
                    let level = (a.1 - b.1).abs() <= 0.01;
                    let rect = [a.0.min(b.0), a.1 - half, a.0.max(b.0), a.1 + half];
                    if let (true, Some(rect), Some(end)) = (level, thin(rect), i.checked_add(2)) {
                        out.push(Drawn { ops: i..=end, rect, crossed: Vec::new() });
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// Whether `m` keeps lines horizontal (no turn or skew).
fn upright(m: &Matrix) -> bool {
    m.0[1].abs() <= 1e-9 && m.0[2].abs() <= 1e-9
}

/// `rect` when it is a thin bar: finite, at most [`THIN`] tall and over three times as long.
fn thin(rect: [f64; 4]) -> Option<[f64; 4]> {
    let (w, h) = (rect[2] - rect[0], rect[3] - rect[1]);
    (rect.iter().all(|v| v.is_finite()) && h <= THIN && w > THIN && w > 3.0 * h).then_some(rect)
}

/// Whether rule `r` is drawn just under `line`'s baseline, across some of its text: its top
/// from a quarter of an em below the baseline to a twentieth above it.
fn under_line(r: [f64; 4], line: &TextLine) -> bool {
    let em = line.size.max(1.0);
    let top = r[3];
    let base = line.origin.baseline;
    line.upright() && top <= base + 0.05 * em && top >= base - 0.25 * em && r[2].min(line.rect[2]) - r[0].max(line.rect[0]) > 0.0
}

/// The rules of `drawn` ([`drawn_rules`]) that are `members`' own: under them and under nothing
/// else. One that runs on under other text too stays when they are rewritten, moved or deleted,
/// and is not drawn again with them, or that text lost its underline.
fn drawn_under(drawn: &[Drawn], members: &[&TextLine]) -> Vec<RangeInclusive<usize>> {
    let own = |r: &[f64; 4]| members.iter().any(|l| l.rect == *r);
    drawn.iter().filter(|d| members.iter().any(|l| under_line(d.rect, l)) && d.crossed.iter().all(own)).map(|d| d.ops.clone()).collect()
}

/// Whether a rule of `drawn` runs under any of `members`, theirs alone or not: they show
/// underlined (Format text's Underline, the editor's text).
pub(crate) fn shows_drawn(drawn: &[Drawn], members: &[&TextLine]) -> bool {
    drawn.iter().any(|d| members.iter().any(|l| under_line(d.rect, l)))
}

/// The marked-content tag around an underline.
const TAG: &[u8] = b"PCUnderline";

/// `ops` (an underline's drawing) inside its tag.
pub(crate) fn tagged(ops: Vec<Op>) -> Vec<Op> {
    let mut out = Vec::with_capacity(ops.len().saturating_add(2));
    out.push(Op::new("BMC", vec![Object::name("PCUnderline")]));
    out.extend(ops);
    out.push(Op::new("EMC", vec![]));
    out
}

/// The underlines of `members`, among the page's `lines`: the tagged ones a rewrite drew
/// ([`tagged_underlines`]), and the rules another program drew under them ([`drawn_rules`]),
/// each one's operators.
pub(crate) fn own_underlines(ops: &[Op], lines: &[TextLine], members: &[&TextLine]) -> Vec<RangeInclusive<usize>> {
    underlines_with(ops, &drawn_rules(ops, lines), members)
}

/// [`own_underlines`] with the page's [`drawn_rules`] read once.
pub(crate) fn underlines_with(ops: &[Op], drawn: &[Drawn], members: &[&TextLine]) -> Vec<RangeInclusive<usize>> {
    let mut found = tagged_underlines(ops, members);
    found.extend(drawn_under(drawn, members));
    found
}

/// The tagged underlines drawn right after the runs of `members`: each one's operators, its `BMC`
/// to its `EMC`. Only text-closing operators (`ET`, `EMC`, `Ts`, and a `TJ` that only moves,
/// as a group move leaves) may come between a run and its underline, which is how a rewrite
/// writes them.
fn tagged_underlines(ops: &[Op], members: &[&TextLine]) -> Vec<RangeInclusive<usize>> {
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    for &run in members.iter().flat_map(|l| l.ops.iter()) {
        let Some(start) = run.checked_add(1) else { continue };
        let Some(open) = (start..ops.len()).find(|&i| ops.get(i).is_none_or(|op| !closes_text(op))) else { continue };
        if !ops.get(open).is_some_and(is_tag) {
            continue;
        }
        let Some(close) = (open..ops.len()).find(|&i| ops.get(i).is_some_and(|op| op.is("EMC"))) else { continue };
        if seen.insert(open) {
            found.push(open..=close);
        }
    }
    found
}

/// Whether a tagged underline follows run operator `run` (see [`own_underlines`]).
fn underline_after(ops: &[Op], run: usize) -> bool {
    run.checked_add(1)
        .and_then(|start| (start..ops.len()).find(|&i| ops.get(i).is_none_or(|op| !closes_text(op))))
        .is_some_and(|open| ops.get(open).is_some_and(is_tag))
}

/// Thai edition: the parts of `line`'s text (byte ranges) that a tagged underline follows. A part
/// underlined on its own, joined into one line with text that isn't, is told apart by its run;
/// a line whose runs can't be told apart is whole when any of it is underlined.
#[cfg(test)]
pub(crate) fn underlined_parts(ops: &[Op], lines: &[TextLine], line: &TextLine) -> Vec<std::ops::Range<usize>> {
    underlined_parts_with(ops, &drawn_rules(ops, lines), line)
}

/// [`underlined_parts`] with the page's [`drawn_rules`] read once. A run is under a rule another
/// program drew when the rule spans its middle.
pub(crate) fn underlined_parts_with(ops: &[Op], drawn: &[Drawn], line: &TextLine) -> Vec<std::ops::Range<usize>> {
    let runs: Vec<(&String, &super::Placed)> = line.runs.iter().map(|r| &r.0).zip(line.placed.iter()).collect();
    if runs.is_empty() || runs.len() != line.placed.len() || runs.len() != line.runs.len() {
        let shown = shows_drawn(drawn, &[line]) || !underlines_with(ops, drawn, &[line]).is_empty();
        return if shown { std::iter::once(0..line.text.len()).collect() } else { Vec::new() };
    }
    let rules: Vec<[f64; 4]> = drawn.iter().filter(|d| under_line(d.rect, line)).map(|d| d.rect).collect();
    // A rule across all of it: the whole line, however its runs read (a word processor shows
    // each letter on its own, and its marks out of order).
    let em = line.size.max(1.0);
    if rules.iter().any(|r| r[0] <= line.rect[0] + 0.5 * em && r[2] >= line.rect[2] - 0.5 * em) {
        return std::iter::once(0..line.text.len()).collect();
    }
    let under_rule = |placed: &super::Placed| {
        let m = Matrix(placed.tm).then(&Matrix(placed.ctm)).0;
        let middle = m[4] + placed.advance * m[0] / 2.0;
        middle.is_finite() && rules.iter().any(|r| r[0] <= middle && middle <= r[2])
    };
    let mut parts: Vec<std::ops::Range<usize>> = Vec::new();
    let mut from = 0;
    for (text, placed) in runs {
        let piece = text.trim();
        let Some(at) = line.text.get(from..).and_then(|rest| rest.find(piece)).map(|k| k + from) else { continue };
        let end = at + piece.len();
        from = end;
        if piece.is_empty() || !(placed.ops.iter().any(|&op| underline_after(ops, op)) || under_rule(placed)) {
            continue;
        }
        match parts.last_mut() {
            // Runs side by side, or with only spaces between, are one part.
            Some(last) if line.text.get(last.end..at).is_some_and(|gap| gap.trim().is_empty()) => last.end = end,
            _ => parts.push(at..end),
        }
    }
    parts
}

/// Every operator index in `ranges`.
pub(crate) fn indexes(ranges: &[RangeInclusive<usize>]) -> impl Iterator<Item = usize> + '_ {
    ranges.iter().flat_map(Clone::clone)
}

fn closes_text(op: &Op) -> bool {
    match op.op.as_slice() {
        b"ET" | b"EMC" | b"Ts" => true,
        b"TJ" => matches!(op.operands.as_slice(), [Object::Array(a)] if a.iter().all(|v| v.as_f64().is_some())),
        _ => false,
    }
}

fn is_tag(op: &Op) -> bool {
    op.is("BMC") && matches!(op.operands.first(), Some(Object::Name(n)) if n.as_slice() == TAG)
}

#[cfg(test)]
mod tests {
    use super::super::{BlockStyle, RangeStyle, lines, rewrite_block, text_blocks, text_lines};

    /// The words underlined on page 0, part by part.
    fn underlined(doc: &pdfcraft_cos::Document) -> Vec<String> {
        let page = lines::page_dict(doc, 0).unwrap();
        let streams = lines::content_streams(doc, &page.dict).unwrap();
        let ops = super::super::joined(&streams).parse().ops;
        let lines = text_lines(doc, 0).unwrap();
        lines
            .iter()
            .flat_map(|l| super::underlined_parts(&ops, &lines, l).into_iter().filter_map(|r| l.text.get(r).map(str::to_owned)).collect::<Vec<_>>())
            .collect()
    }

    /// Thai edition: a part underlined on its own keeps its underline, alone, through the next
    /// rewrite of its paragraph (it was read as the whole paragraph's and underlined all of it).
    #[test]
    fn a_part_underlined_alone_stays_alone_through_a_rewrite() {
        let mut doc = crate::tests::text_page("BT /F1 12 Tf 72 700 Td (Hello brave world) Tj ET");
        let range = RangeStyle {
            range: 0..5,
            family: None,
            resource: None,
            size: None,
            color: None,
            underline: Some(true),
            char_spacing: None,
            scale: None,
            rise: None,
        };
        rewrite_block(&mut doc, 0, 0, None, &BlockStyle { ranges: vec![range], ..Default::default() }).unwrap();
        assert_eq!(underlined(&doc), vec!["Hello".to_string()]);
        let b = text_blocks(&doc, 0).unwrap().remove(0);
        rewrite_block(&mut doc, 0, 0, Some(&b.editor_text), &BlockStyle::default()).unwrap();
        assert_eq!(underlined(&doc), vec!["Hello".to_string()], "still only Hello");
    }
    /// Thai edition: underlining a part keeps the paragraph one paragraph. The part is drawn in a
    /// text object of its own, touching the rest ("เรื่อง" against its dotted leader), inside the
    /// rewrite's marked-content scope; read as a separate label touching it, it split the
    /// paragraph, and the open editor lost its selection.
    #[test]
    fn touching_text_objects_in_one_marked_scope_are_one_paragraph() {
        // Helvetica "Hello" at 12 pt is 27.336 pt wide: the dots, in a content stream of their
        // own, start where it ends.
        let (hello, dots) = ("BT /F1 12 Tf 72 700 Td (Hello) Tj ET", "BT /F1 12 Tf 99.336 700 Td (....) Tj ET");
        let doc = crate::tests::split_page(&format!("/P BMC {hello}"), &format!("{dots} EMC"));
        let blocks = text_blocks(&doc, 0).unwrap();
        assert_eq!(blocks.iter().map(|b| b.editor_text.as_str()).collect::<Vec<_>>(), vec!["Hello...."], "{blocks:?}");
        // Without a scope of their own they stay apart, as labels dragged against each other do (#594).
        assert_eq!(text_blocks(&crate::tests::split_page(hello, dots), 0).unwrap().len(), 2);
    }
}
