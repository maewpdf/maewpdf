//! Tables with no grid (MaewPDF): rows of short texts side by side, in columns the page keeps
//! apart. The detection in [`crate::layout`] looks for shared left edges, so a column of amounts
//! set to the right is no column to it and is left out of the table. Here a column is wherever
//! white space runs down the page between texts, and every text beside a row belongs to it.
//!
//! A workbook takes every table found so. Word takes one only where the other detection loses
//! text of it ([`mend`]), as a form's fields side by side read as a table here too.

use crate::layout::{Block, Cell, HAlign, Page, Table, lines_text};
use crate::lists::number_prefix;
use crate::xlsx::number::{Value, read};

/// More texts than this on a page make no table without a grid: comparing them is quadratic.
const MAX_BLOCKS: usize = 4_000;
const MAX_COLS: usize = 64;

/// One cell's texts, from left to right, and the box round them.
struct Piece {
    blocks: Vec<usize>,
    rect: [f64; 4],
}

/// What a cell holds: its blocks, the box round them and the columns it spans.
type Filled = (Vec<usize>, [f64; 4], usize);

/// Which columns a table has: their left and right ends.
type Columns = Vec<[f64; 2]>;

/// How far (points) the ends of a column's texts may lie apart and still be one edge.
const SAME_EDGE: f64 = 3.0;

/// The tables among the blocks `taken` leaves, top to bottom, each with the blocks it holds.
pub(crate) fn aligned_tables(page: &Page, taken: &[bool]) -> Vec<(Table, Vec<usize>)> {
    let free: Vec<usize> = page
        .blocks
        .iter()
        .enumerate()
        .filter(|(i, b)| {
            !taken.get(*i).copied().unwrap_or(false)
                && !b.bullet
                && b.rotation.abs() < 0.1
                && b.rect.iter().all(|v| v.is_finite())
                && b.size.is_finite()
                && !b.text.trim().is_empty()
                // A tall block is a paragraph or a column of a newspaper page, not a cell.
                && b.rect[3] - b.rect[1] <= b.size * 5.0
        })
        .map(|(i, _)| i)
        .collect();
    if free.len() > MAX_BLOCKS {
        return Vec::new();
    }
    let rows = rows(&page.blocks, free);
    let mut out = Vec::new();
    let mut at = 0;
    while at < rows.len() {
        let end = run_end(&rows, at);
        if let Some(run) = rows.get(at..end)
            && let Some(table) = table(page, run)
        {
            out.push((table, run.iter().flatten().flat_map(|p| p.blocks.iter().copied()).collect()));
        }
        at = end.max(at + 1);
    }
    out
}

/// Puts the tables that [`crate::layout`] found in part, or missed, right: `found` are its tables
/// without a grid, and `taken` the blocks they hold. A table is put in the place of those it
/// covers when one of them leaves out text that sits beside its rows, or when a column of at
/// least three amounts set to the right shows that it is one. `skip` marks blocks of no table.
pub(crate) fn mend(page: &Page, skip: &[bool], found: &mut Vec<Table>, taken: &mut [bool]) {
    let is = |of: &[bool], b: usize| of.get(b).copied().unwrap_or(false);
    let middle = |b: usize, t: &Table| {
        page.blocks.get(b).is_some_and(|b| {
            let (x, y) = ((b.rect[0] + b.rect[2]) / 2.0, (b.rect[1] + b.rect[3]) / 2.0);
            t.rect[0] <= x && x <= t.rect[2] && t.rect[1] <= y && y <= t.rect[3]
        })
    };
    for (mut table, blocks) in aligned_tables(page, skip) {
        let mut holds = vec![false; page.blocks.len()];
        blocks.iter().for_each(|b| holds.get_mut(*b).into_iter().for_each(|h| *h = true));
        // The tables it shares a block with. One that holds text it does not is left as it is, as
        // is one whose cells the page's rules keep apart.
        let shares = |t: &Table| blocks.iter().any(|b| is(taken, *b) && middle(*b, t));
        let old: Vec<usize> = found.iter().enumerate().filter(|(_, t)| shares(t)).map(|(i, _)| i).collect();
        let covers = |t: &Table| t.ruled.is_none() && (0..page.blocks.len()).all(|b| is(&holds, b) || !is(taken, b) || !middle(b, t));
        if !old.iter().filter_map(|i| found.get(*i)).all(covers) {
            continue;
        }
        let beside = |b: usize, t: &Table| {
            page.blocks.get(b).is_some_and(|b| {
                let y = (b.rect[1] + b.rect[3]) / 2.0;
                t.rect[1] <= y && y <= t.rect[3]
            })
        };
        let loses = old.iter().filter_map(|i| found.get(*i)).any(|t| blocks.iter().any(|b| !is(taken, *b) && beside(*b, t)));
        if !loses && !(old.is_empty() && amounts(&table)) {
            continue;
        }
        old.iter().rev().for_each(|i| drop(found.remove(*i)));
        blocks.iter().for_each(|b| taken.get_mut(*b).into_iter().for_each(|t| *t = true));
        start_at_text(&mut table, &page.blocks, &blocks);
        found.push(table);
    }
}

/// Each cell of `row` with the column it starts in.
fn placed(row: &[Cell]) -> impl Iterator<Item = (usize, &Cell)> {
    row.iter().scan(0usize, |at, c| {
        let here = *at;
        *at = at.saturating_add(c.span);
        Some((here, c))
    })
}

/// Starts each column where its leftmost text does, so a heading stands where the page has it.
/// One after amounts set to the right starts half way still: they end at the column's edge.
fn start_at_text(t: &mut Table, blocks: &[Block], of: &[usize]) {
    let mut right = vec![false; t.cols.len()];
    for (at, c) in t.rows.iter().flat_map(|r| placed(r)) {
        right.get_mut(at).into_iter().for_each(|r| *r |= c.align == Some(HAlign::Right));
    }
    let lefts: Vec<f64> = of.iter().filter_map(|b| blocks.get(*b)).map(|b| b.rect[0]).collect();
    let ends: Vec<f64> = t.cols.iter().skip(1).copied().chain([f64::MAX]).collect();
    for (i, (start, end)) in t.cols.iter_mut().zip(ends).enumerate().skip(1) {
        if !right.get(i - 1).copied().unwrap_or(false) {
            let first = lefts.iter().copied().filter(|x| *x >= *start && *x < end).fold(f64::MAX, f64::min);
            if first < end {
                *start = first;
            }
        }
    }
}

/// An amount about as wide as its cell touches both its sides and reads as set to the left, or
/// in the middle: where others in its column are set to the right, so is it.
pub(crate) fn even_amounts(t: &mut Table) {
    let number = |c: &Cell| c.span == 1 && matches!(read(&c.text), Value::Number(_));
    let mut right = vec![false; t.cols.len()];
    for (at, c) in t.rows.iter().flat_map(|r| placed(r)) {
        if c.align == Some(HAlign::Right) && number(c) {
            right.get_mut(at).into_iter().for_each(|r| *r = true);
        }
    }
    for row in &mut t.rows {
        let mut at = 0usize;
        for c in row {
            if right.get(at).copied().unwrap_or(false) && number(c) {
                c.align = Some(HAlign::Right);
            }
            at = at.saturating_add(c.span);
        }
    }
}

/// Whether one of three columns or more holds at least three amounts set to the right. Two
/// columns may as well be a table of contents.
fn amounts(t: &Table) -> bool {
    let mut count = vec![0usize; t.cols.len()];
    for (at, c) in t.rows.iter().flat_map(|r| placed(r)) {
        if c.align == Some(HAlign::Right) && matches!(read(&c.text), Value::Number(_)) {
            count.get_mut(at).into_iter().for_each(|n| *n += 1);
        }
    }
    t.cols.len() >= 3 && count.iter().any(|n| *n >= 3)
}

/// Where a column's texts sit across it: `boxes` are their left and right ends. `None` when they
/// share their left ends, or no end at all.
fn set_to(boxes: &[[f64; 2]]) -> Option<(HAlign, f64)> {
    let one = |of: &dyn Fn(&[f64; 2]) -> f64| {
        let (low, high) = boxes.iter().map(of).fold((f64::MAX, f64::MIN), |(l, h), v| (l.min(v), h.max(v)));
        (high - low <= SAME_EDGE).then_some((low + high) / 2.0)
    };
    if boxes.len() < 2 || one(&|b| b[0]).is_some() {
        return None;
    }
    one(&|b| b[1]).map(|x| (HAlign::Right, x)).or_else(|| one(&|b| (b[0] + b[1]) / 2.0).map(|x| (HAlign::Center, x)))
}

/// The blocks as rows from top to bottom, each its pieces from left to right. Texts that run on
/// from each other (a word in bold) are one piece.
fn rows(blocks: &[Block], mut free: Vec<usize>) -> Vec<Vec<Piece>> {
    let block = |i: &usize| blocks.get(*i);
    let top = |i: &usize| block(i).map_or(0.0, |b| b.rect[3]);
    free.sort_by(|a, b| top(b).total_cmp(&top(a)));
    let mut lines: Vec<(Vec<usize>, [f64; 2])> = Vec::new();
    for i in free {
        let Some(b) = block(&i) else { continue };
        let (low, high) = (b.rect[1], b.rect[3]);
        match lines.last_mut() {
            // Beside the row's first text for more than half the height of the lower of them.
            Some((row, [l, h])) if h.min(high) - l.max(low) > 0.5 * (*h - *l).min(high - low) => row.push(i),
            _ => lines.push((vec![i], [low, high])),
        }
    }
    lines
        .into_iter()
        .map(|(mut row, _)| {
            row.sort_by(|a, b| block(a).map_or(0.0, |b| b.rect[0]).total_cmp(&block(b).map_or(0.0, |b| b.rect[0])));
            let mut pieces: Vec<Piece> = Vec::new();
            for i in row {
                let Some(b) = block(&i) else { continue };
                match pieces.last_mut().filter(|p| b.rect[0] - p.rect[2] < 0.6 * b.size) {
                    Some(p) => {
                        p.blocks.push(i);
                        p.rect = [p.rect[0], p.rect[1].min(b.rect[1]), p.rect[2].max(b.rect[2]), p.rect[3].max(b.rect[3])];
                    }
                    None => pieces.push(Piece { blocks: vec![i], rect: b.rect }),
                }
            }
            pieces
        })
        .collect()
}

/// Where the run of rows that starts at `start` ends: rows of several pieces close under each
/// other, with a row of one piece between two of them, and a last one that reaches over two
/// columns (a line of totals).
fn run_end(rows: &[Vec<Piece>], start: usize) -> usize {
    let several = |i: usize| rows.get(i).is_some_and(|r| r.len() >= 2);
    if !several(start) {
        return start + 1;
    }
    let close = |i: usize| {
        let (Some(above), Some(below)) = (rows.get(i), rows.get(i + 1)) else { return false };
        let low = above.iter().map(|p| p.rect[1]).fold(f64::MAX, f64::min);
        let high = below.iter().map(|p| p.rect[3]).fold(f64::MIN, f64::max);
        let height = above.iter().chain(below).map(|p| p.rect[3] - p.rect[1]).fold(f64::MAX, f64::min);
        low - high <= height * 2.5
    };
    let mut end = start + 1;
    while close(end - 1) {
        if several(end) {
            end += 1;
        } else if close(end) && several(end + 1) {
            end += 2;
        } else {
            break;
        }
    }
    let over_two = |p: &Piece| {
        rows.get(start..end).unwrap_or_default().iter().any(|r| r.iter().filter(|q| p.rect[0] < q.rect[2] && q.rect[0] < p.rect[2]).count() >= 2)
    };
    if close(end - 1) && rows.get(end).and_then(|r| r.first()).is_some_and(over_two) {
        end += 1;
    }
    end
}

/// The columns of `run`: texts that share a stretch of the page's width share a column.
fn columns(run: &[Vec<Piece>]) -> Columns {
    // A text that reaches over two texts of another row spans their columns; it draws none.
    let spans = |p: &Piece| run.iter().any(|r| r.iter().filter(|q| p.rect[0] + 1.0 < q.rect[2] && q.rect[0] + 1.0 < p.rect[2]).count() >= 2);
    let mut found: Vec<(f64, f64, Vec<usize>)> = Vec::new(); // left, right, rows
    let mut boxes: Vec<(f64, f64, usize)> = run
        .iter()
        .enumerate()
        .flat_map(|(r, row)| row.iter().filter(|p| row.len() >= 2 && !spans(p)).map(move |p| (p.rect[0], p.rect[2], r)))
        .collect();
    boxes.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (left, right, r) in boxes {
        match found.last_mut() {
            Some((_, end, rows)) if left < *end => {
                *end = end.max(right);
                rows.push(r);
            }
            _ => found.push((left, right, vec![r])),
        }
    }
    // A heading set to the left over amounts set to the right shares no stretch with them: it
    // joins the neighbour that has no heading.
    let mut out: Vec<(f64, f64, Vec<usize>)> = Vec::new();
    for (left, right, rows) in found {
        let heading = |rows: &[usize]| rows.iter().all(|r| *r == 0);
        match out.last_mut() {
            Some((_, end, before)) if (heading(before) && !rows.contains(&0)) || (heading(&rows) && !before.contains(&0)) => {
                *end = right;
                before.extend(rows);
            }
            _ => out.push((left, right, rows)),
        }
    }
    out.into_iter().map(|(l, r, _)| [l, r]).collect()
}

fn table(page: &Page, run: &[Vec<Piece>]) -> Option<Table> {
    let columns = columns(run);
    let n = columns.len();
    let full = run.iter().filter(|r| r.len() >= 2).count();
    // Two rows of two are as likely a signature and a date.
    if !(2..=MAX_COLS).contains(&n) || full < 2 || n == 2 && full < 3 {
        return None;
    }
    let text = |p: &Piece| lines_text(&page.blocks, &p.blocks);
    // Numbers before lines are a list.
    if n == 2 && run.iter().all(|r| r.first().is_some_and(|p| number_prefix(&text(p)).is_some_and(|n| n.3.is_empty()))) {
        return None;
    }
    let area = |r: &[f64; 4]| (r[2] - r[0]) * (r[3] - r[1]);
    let all = || run.iter().flatten().map(|p| p.rect);
    let rect = [
        all().map(|r| r[0]).fold(f64::MAX, f64::min),
        all().map(|r| r[1]).fold(f64::MAX, f64::min),
        all().map(|r| r[2]).fold(f64::MIN, f64::max),
        all().map(|r| r[3]).fold(f64::MIN, f64::max),
    ];
    // How each column is set, from the texts under its heading, which may be set otherwise.
    let sides: Vec<Option<(HAlign, f64)>> = columns
        .iter()
        .map(|c| {
            let inside = |p: &&Piece| c[0] - 1.0 <= p.rect[0] && p.rect[2] <= c[1] + 1.0;
            let boxes: Vec<[f64; 2]> = run.iter().skip(1).flatten().filter(inside).map(|p| [p.rect[0], p.rect[2]]).collect();
            set_to(&boxes)
        })
        .collect();
    let shades: Vec<&crate::Shape> = page.shapes.iter().filter(|s| !s.rule && !s.dot && area(&s.rect) <= area(&rect) * 1.5).take(2_000).collect();
    let rows = run
        .iter()
        .map(|row| {
            let mut cells: Vec<Option<Filled>> = vec![None; n];
            let mut last = 0;
            for p in row {
                // Its columns; none, and it goes to the nearest.
                let over = |c: &[f64; 2]| c[1].min(p.rect[2]) - c[0].max(p.rect[0]);
                let first = columns.iter().position(|c| over(c) > 0.0).unwrap_or_else(|| {
                    let nearest = columns.iter().enumerate().max_by(|a, b| over(a.1).total_cmp(&over(b.1)));
                    nearest.map_or(0, |(i, _)| i)
                });
                let first = first.max(last);
                let span = columns.iter().skip(first).filter(|c| over(c) > 1.0).count().max(1);
                last = first;
                match cells.get_mut(first) {
                    Some(Some((blocks, _, wide))) => {
                        blocks.extend(&p.blocks);
                        *wide = (*wide).max(span);
                    }
                    Some(empty) => *empty = Some((p.blocks.clone(), p.rect, span)),
                    None => {}
                }
            }
            let mut out = Vec::with_capacity(n);
            let mut c = 0;
            while c < n {
                // A cell reaches as far as the next one lets it.
                let filled = cells.get_mut(c).and_then(Option::take);
                let room = 1 + cells.iter().skip(c + 1).take_while(|x| x.is_none()).count();
                let (blocks, at, span) = filled.unwrap_or((Vec::new(), [0.0; 4], 1));
                let span = span.min(room);
                let look = blocks.first().and_then(|b| page.blocks.get(*b));
                let align = sides.get(c).copied().flatten().filter(|_| look.is_some() && span == 1).and_then(|(side, edge)| {
                    let x = if side == HAlign::Right { at[2] } else { (at[0] + at[2]) / 2.0 };
                    ((x - edge).abs() <= SAME_EDGE).then_some(side)
                });
                let (x, y) = ((at[0] + at[2]) / 2.0, (at[1] + at[3]) / 2.0);
                let fill = shades.iter().rev().find(|s| look.is_some() && s.rect[0] <= x && x <= s.rect[2] && s.rect[1] <= y && y <= s.rect[3]);
                out.push(Cell {
                    text: lines_text(&page.blocks, &blocks),
                    size: look.map_or(11.0, |b| b.size),
                    bold: look.is_some_and(|b| b.bold),
                    italic: look.is_some_and(|b| b.italic),
                    color: look.map_or([0.0; 3], |b| b.color),
                    span,
                    font: look.map(|b| b.font.clone()).unwrap_or_default(),
                    fill: fill.map(|s| s.color).filter(|c| c.iter().any(|v| *v < 0.98)),
                    align,
                });
                c += span;
            }
            out
        })
        .collect();
    // A column starts half way from the one before it.
    let mut edges = vec![rect[0]];
    edges.extend(columns.windows(2).filter_map(|w| Some((w.first()?[1] + w.get(1)?[0]) / 2.0)));
    Some(Table { rect, cols: edges, rows, borders: None, row_heights: Vec::new(), ruled: None })
}
